//! Settings › Dictation's Speech to text section: the engine (Hex, Superwhisper, OpenAI, xAI) with the key a
//! cloud engine needs right under it, the language, the hotkey and its mode, the microphone and
//! Insert with spacing.
//!
//! The engine, models and language belong to the computer whose
//! gxserver transcribes, so the page reads and writes them through `/api/readDictateSettings` and
//! `/api/setDictateSettings` on the machine the picker at the top shows (this computer, or a
//! connected remote one: `store_machine_gxserver_rpc`). The hotkey mode, the microphone and Insert
//! with spacing are this app's own settings.
//!
//! CDXC:VoiceMode 2026-11-05 DECISION: User (Q1257, Q1269 and the settings mockup): Dictate and the
//! voice agent each pick their own engine, shown as two separate sections of one Voice page under
//! App; the engine picker sits first under Dictate with the hotkey, microphone and clean-up after
//! it. Q1272: nothing switches engine behind the user's back. Since 2026-11-08 the engines are Hex,
//! OpenAI and xAI (CDXC:Dictate in server/src/voice_agent/speech/retired.rs) and the page is
//! Settings › Dictation (CDXC:VoiceMode 2026-11-08 in packages/settings-catalog/src/pages/dictation.rs). Q1275: settings are per
//! computer, so the page follows the machine picker like Agents and Integrations.
//! SEE-ALSO: server/src/voice_agent/speech/http.rs (the routes), voice_agent.rs (the page),
//! apps/desktop/src/app/voice_agent/dictate_hotkey.rs, microphones.rs.
use super::super::super::native_modal_kit::*;
use super::super::catalog::SettingOption;
use super::super::fields::{
    ButtonVariant, Options, RowCard, RowCardTone, RowSpec, Wait, card_inset, format_hotkey_label,
    keep_answer, last_answer, row_card, setting_row, settings_button, settings_segmented,
    settings_select, toggle_field_with, with_row_card,
};
use super::super::model::SettingsTabId;
use super::super::palette::SettingsPalette;
use super::super::saves::{Call, Notice, send};
use super::super::store::{SettingsStore, post_store_message, store_machine_gxserver_rpc};
use super::voice_agent::VoiceAgentTab;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Task, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::time::Duration;

mod hex;
mod notice;
pub(crate) mod shape;

const READ_TIMEOUT: Duration = Duration::from_secs(15);

pub(super) const ENGINE: &str = "dictateEngine";
pub(super) const OPENAI_KEY: &str = "dictateOpenaiKey";
pub(super) const XAI_KEY: &str = "dictateXaiKey";
pub(super) const LANGUAGE: &str = "dictateLanguage";
pub(super) const HOTKEY: &str = "dictateHotkey";
pub(super) const HOTKEY_MODE: &str = "dictateHotkeyMode";
pub(super) const MICROPHONE: &str = "dictateMicrophone";
pub(super) const SPACING: &str = "dictateInsertSpacing";

/// How many rows (of Hex's, how many lines) the engine had the last time, for their skeletons
/// (`SettingsStore::skeleton_rows`).
pub(crate) const HEX_LINES: &str = "dictation/hexLines";
const KEY_ROWS: &str = "dictation/keyRows";
const LANGUAGE_ROWS: &str = "dictation/languageRows";
pub(crate) const REMOVE_ROWS: &str = "dictation/removeRows";
/// Which engines the picker had beside OpenAI and xAI: they make it wider.
const HEX_CHOICES: &str = "dictation/hexChoices";
const SUPERWHISPER_CHOICES: &str = "dictation/superwhisperChoices";

/// The hotkey Dictate ships with, and the one offered when macOS takes it.
const DEFAULT_CHORD: &str = "ctrl+alt+space";
const MAC_FALLBACK_CHORD: &str = "ctrl+alt+d";
const DICTATE_HOTKEY_ID: &str = "toggleDictation";

/// What the page knows about the shown computer's Dictate.
pub(crate) struct DictateState {
    /// `/api/readDictateSettings`' answer, `None` until it arrived.
    answer: Option<Value>,
    /// The first answer, while Hex is asked whether Remove Hex has a row: both show at once, so
    /// that row pushes nothing down (CDXC:Settings 2026-12-29 in fields/steady.rs).
    held: Option<Value>,
    /// The machine `answer` is from (`None`: this computer).
    machine: Option<String>,
    read_error: Option<String>,
    /// A read is on its way.
    reading: bool,
    /// The last change's failure, shown under the section.
    action_error: Option<String>,
    devices_requested: bool,
    /// What Remove Hex would free, when the shown computer's Hex is Ghostex's to remove (`hex.rs`).
    hex_removable: Option<u64>,
    /// `hex_removable` is this visit's own answer; until then Remove waits.
    hex_checked: bool,
    /// Since when it waits.
    wait: Wait,
    hex_remove_confirm: bool,
    hex_remove_focus: gpui::FocusHandle,
    /// The computers whose Hex is being removed.
    hex_removing: BTreeSet<Option<String>>,
    /// Open Hex was pressed and the row is checking again until Hex runs.
    hex_opening: Option<Task<()>>,
}

impl DictateState {
    pub(crate) fn new(cx: &mut Context<VoiceAgentTab>) -> Self {
        Self {
            answer: None,
            held: None,
            machine: None,
            read_error: None,
            reading: false,
            action_error: None,
            devices_requested: false,
            hex_removable: None,
            hex_checked: false,
            wait: Wait::default(),
            hex_remove_confirm: false,
            hex_remove_focus: cx.focus_handle(),
            hex_removing: BTreeSet::new(),
            hex_opening: None,
        }
    }
}

impl DictateState {
    /// The machine shown (`None`: this computer).
    pub(crate) fn machine(&self) -> Option<&str> {
        self.machine.as_deref()
    }

    /// The settings are still to come, or couldn't be read: their rows are skeletons.
    pub(super) fn unread(&self) -> bool {
        self.answer.is_none()
    }

    pub(super) fn read_error(&self) -> Option<&str> {
        self.read_error.as_deref()
    }

    pub(super) fn reading(&self) -> bool {
        self.reading
    }
}

/// Whether Hex is asked too if it is Ghostex's to remove.
fn hex_installed(answer: &Value) -> bool {
    matches!(
        answer["hex"]["state"].as_str(),
        Some("ready" | "notRunning")
    )
}

impl VoiceAgentTab {
    fn picked_machine(&self, cx: &gpui::App) -> Option<String> {
        self.store.read(cx).picked_machine().map(str::to_string)
    }

    /// Reads the shown computer's Dictate settings (again when the picker moved).
    pub(super) fn read_dictate(&mut self, cx: &mut Context<Self>) {
        let machine = self.picked_machine(cx);
        let page = cx.entity().downgrade();
        let asked = machine.clone();
        store_machine_gxserver_rpc(
            &self.store,
            machine.as_deref(),
            "/api/readDictateSettings",
            json!({}),
            READ_TIMEOUT,
            move |result, cx| {
                let _ = page.update(cx, |page, cx| {
                    if page.picked_machine(cx) != asked {
                        return;
                    }
                    page.dictate.reading = false;
                    match result {
                        Ok(answer) => page.take_dictate_answer(asked, answer, cx),
                        // Known values make way for the error: they may be old.
                        Err(error) => {
                            page.dictate.answer = None;
                            page.dictate.read_error = Some(error);
                        }
                    }
                    cx.notify();
                });
            },
            cx,
        );
        // What the last answer said shows until this one comes.
        self.dictate.answer = last_answer("dictation", machine.as_deref(), "settings");
        self.dictate.hex_removable =
            last_answer::<Option<u64>>("dictation", machine.as_deref(), "hexRemovable").flatten();
        self.dictate.hex_checked = false;
        self.dictate.wait = Wait::begin(cx);
        self.dictate.held = None;
        self.dictate.reading = true;
        if self.dictate.machine != machine {
            self.dictate.read_error = None;
        }
        self.dictate.machine = machine;
        if !self.dictate.devices_requested {
            self.dictate.devices_requested = true;
            post_store_message(&self.store, json!({ "type": "requestDictateDevices" }), cx);
        }
    }

    /// The page follows the machine picker.
    pub(super) fn sync_dictate_machine(&mut self, cx: &mut Context<Self>) {
        if self.picked_machine(cx) != self.dictate.machine {
            self.read_dictate(cx);
        }
    }

    /// Takes the settings of the computer `asked`, if it is still the one shown.
    fn take_dictate_answer(
        &mut self,
        asked: Option<String>,
        answer: Value,
        cx: &mut Context<Self>,
    ) {
        if self.dictate.machine != asked {
            return;
        }
        self.dictate.read_error = None;
        let installed = hex_installed(&answer);
        if installed && self.dictate.answer.is_none() {
            self.dictate.held = Some(answer);
        } else {
            self.show_dictate_answer(answer);
        }
        self.read_hex_removable(installed, cx);
    }

    fn show_dictate_answer(&mut self, answer: Value) {
        keep_answer(
            "dictation",
            self.dictate.machine(),
            "settings",
            answer.clone(),
        );
        self.dictate.held = None;
        self.dictate.answer = Some(answer);
    }

    /// What Remove Hex would free, or that it has no row; the answer that waited for it shows now.
    fn take_hex_removable(&mut self, bytes: Option<u64>) {
        keep_answer("dictation", self.dictate.machine(), "hexRemovable", bytes);
        self.dictate.hex_removable = bytes;
        self.dictate.hex_checked = true;
        if let Some(answer) = self.dictate.held.take() {
            self.show_dictate_answer(answer);
        }
    }

    /// Saves part of the settings (`/api/setDictateSettings`), which answers the whole object.
    fn set_dictate(&mut self, patch: Value, cx: &mut Context<Self>) {
        // Shown at once; the answer brings gxserver's own copy.
        if let (Some(answer), Some(fields)) = (self.dictate.answer.as_mut(), patch.as_object()) {
            for (key, value) in fields {
                answer["settings"][key] = value.clone();
            }
        }
        self.dictate.action_error = None;
        let machine = self.picked_machine(cx);
        let call = Call {
            store: &self.store,
            machine: machine.as_deref(),
            path: "/api/setDictateSettings",
            params: json!({ "patch": patch }),
            timeout: READ_TIMEOUT,
            notice: Some(Notice::new(&self.store, machine.as_deref(), cx)),
        };
        let (shown, asked) = (machine.clone(), machine.clone());
        send(
            cx.entity().downgrade(),
            call,
            move |page| page.dictate.machine == shown,
            move |page, result, cx| match result {
                Ok(answer) => page.take_dictate_answer(asked, answer, cx),
                Err(error) => {
                    page.dictate.action_error = Some(error);
                    page.read_dictate(cx);
                }
            },
            cx,
        );
        cx.notify();
    }

    /// `/api/readDictateSettings` again without clearing what the page shows.
    fn refresh_dictate_quietly(&mut self, cx: &mut Context<Self>) {
        let machine = self.picked_machine(cx);
        let page = cx.entity().downgrade();
        let asked = machine.clone();
        store_machine_gxserver_rpc(
            &self.store,
            machine.as_deref(),
            "/api/readDictateSettings",
            json!({}),
            READ_TIMEOUT,
            move |result, cx| {
                let _ = page.update(cx, |page, cx| {
                    if page.picked_machine(cx) == asked
                        && let Ok(answer) = result
                    {
                        page.take_dictate_answer(asked, answer, cx);
                        cx.notify();
                    }
                });
            },
            cx,
        );
    }

    fn dictate_settings(&self) -> Option<&Value> {
        self.dictate
            .answer
            .as_ref()
            .map(|answer| &answer["settings"])
    }

    /// The Dictate section's rows, in the mockup's order.
    pub(super) fn dictate_rows(
        &mut self,
        p: &SettingsPalette,
        visible: &dyn Fn(&str) -> bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        // Last on the card: right under Hex's row it split Language, which depends on the engine,
        // from it.
        let mut remove_hex = None;
        // The last change's failure, inside the Engine row (or the line that stands in for it).
        let mut action_card = self
            .dictate
            .action_error
            .as_deref()
            .map(|error| dictate_action_card(error).render(p));
        let unread = self.dictate.unread();
        let last_time = |list: &str, guess: usize| self.store.read(cx).skeleton_rows(list, guess);
        let (hex_lines, key_rows) = (last_time(HEX_LINES, 1), last_time(KEY_ROWS, 0));
        let (language_rows, remove_rows) = (last_time(LANGUAGE_ROWS, 1), last_time(REMOVE_ROWS, 0));
        if visible(ENGINE) {
            let row = self.engine_row(p, cx);
            rows.push(with_row_card(row, action_card.take()));
        }
        if unread {
            // The engine decides which rows follow it: as many skeletons as the last time.
            if visible(ENGINE) && hex_lines > 0 {
                rows.push(self.hex_row_coming(p, hex_lines, cx));
            }
            if visible(ENGINE) && key_rows > 0 {
                rows.extend(self.engine_key_row(p, visible, window, cx));
            }
            if visible(LANGUAGE) && language_rows > 0 {
                rows.extend(self.language_row(p, window, cx));
            }
            if visible(ENGINE) && remove_rows > 0 {
                remove_hex = Some(self.hex_remove_row_coming(p, cx));
            }
        } else {
            let mut hex_lines = 0;
            if visible(ENGINE)
                && let Some((row, lines)) = self.hex_row(p, window, cx)
            {
                rows.push(row);
                hex_lines = lines;
                remove_hex = self.hex_remove_row(p, cx);
            }
            let key_row = self.engine_key_row(p, visible, window, cx);
            let language_row = if visible(LANGUAGE) {
                self.language_row(p, window, cx)
            } else {
                None
            };
            // Only of this computer, and never what a search left of the rows.
            if self.dictate.machine.is_none() && visible(ENGINE) && visible(LANGUAGE) {
                let shown = [
                    (HEX_LINES, hex_lines),
                    (KEY_ROWS, usize::from(key_row.is_some())),
                    (LANGUAGE_ROWS, usize::from(language_row.is_some())),
                    (REMOVE_ROWS, usize::from(remove_hex.is_some())),
                ];
                self.store.update(cx, |store, cx| {
                    for (list, count) in shown {
                        store.remember_rows(list, count, cx);
                    }
                });
            }
            rows.extend(key_row);
            rows.extend(language_row);
        }
        // The hotkey, microphone and spacing are this computer's own.
        let here = self.dictate.machine.is_none();
        if here && visible(HOTKEY) {
            rows.push(self.hotkey_row(p, cx));
        }
        if here && visible(HOTKEY_MODE) {
            rows.push(self.hotkey_mode_row(p, cx));
        }
        if here && visible(MICROPHONE) {
            rows.push(self.microphone_row(p, window, cx));
        }
        if here && visible(SPACING) {
            rows.push(self.spacing_row(p, cx));
        }
        rows.extend(remove_hex);
        // A search that finds only those, with another computer picked, says where they are.
        let own = [HOTKEY, HOTKEY_MODE, MICROPHONE, SPACING];
        if !here && rows.is_empty() && own.into_iter().any(|row| visible(row)) {
            rows.push(
                div()
                    .px(px(16.0))
                    .py(px(12.0))
                    .text_size(px(12.5))
                    .text_color(hsla(p.muted))
                    .child(ghostex_i18n::tr(
                        "The hotkey, microphone and spacing are each computer's own. Go back to this computer to change them.",
                    ))
                    .into_any_element(),
            );
        }
        // A search that hides the Engine row still shows the failure, under the rows it found.
        if let Some(card) = action_card {
            rows.push(card_inset(card));
        }
        rows
    }

    /// Insert with spacing, this app's own setting.
    fn spacing_row(&mut self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        let (title, subtitle, _) = Self::catalog_row(SPACING).unwrap_or_default();
        let on = self.store.read(cx).values().bool(SPACING);
        toggle_field_with(
            p,
            SPACING,
            RowSpec::new(title).description(subtitle),
            on,
            None,
            |page: &mut Self, on, _window, cx| {
                page.store
                    .update(cx, |store, cx| store.update_setting(SPACING, json!(on), cx));
            },
            cx,
        )
    }

    /// The engine picker.
    fn engine_row(&mut self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        let (title, subtitle, _) = Self::catalog_row(ENGINE).unwrap_or_default();
        let answer = self.dictate.answer.clone().unwrap_or_default();
        let engine = answer["settings"]["engine"]
            .as_str()
            .unwrap_or("hex")
            .to_string();
        // Hex first, as the recommended engine, where Hex 3 ships for the shown computer
        // (CDXC:Dictate 2026-11-07); a computer already set to it keeps the choice in view.
        let unread = self.dictate.unread();
        let last_time = |list: &str, guess: usize| self.store.read(cx).skeleton_rows(list, guess);
        let hex = if unread {
            last_time(HEX_CHOICES, 1) > 0
        } else {
            Self::hex_offered(&answer) || engine == "hex"
        };
        let hex = hex.then_some(("Hex", "hex"));
        // Superwhisper where it is installed on the shown computer (Linux, Omarchy ships it;
        // CDXC:Dictate 2026-11-14 in server/src/voice_agent/speech/superwhisper.rs).
        let superwhisper = if unread {
            last_time(SUPERWHISPER_CHOICES, 0) > 0
        } else {
            answer["superwhisper"]["available"] == true || engine == "superwhisper"
        };
        if !unread && self.dictate.machine.is_none() {
            let choices = [
                (HEX_CHOICES, hex.is_some()),
                (SUPERWHISPER_CHOICES, superwhisper),
            ];
            self.store.update(cx, |store, cx| {
                for (list, offered) in choices {
                    store.remember_rows(list, usize::from(offered), cx);
                }
            });
        }
        let superwhisper = superwhisper.then_some(("Superwhisper", "superwhisper"));
        let options = hex
            .into_iter()
            .chain(superwhisper)
            .chain([("OpenAI", "openai"), ("xAI", "xai")])
            .map(|(label, value)| SettingOption {
                label: label.to_string(),
                value: value.to_string(),
            })
            .collect::<Vec<_>>();
        let control = settings_segmented(
            p,
            "dictate-engine",
            &options,
            Some(engine.as_str()),
            |page: &mut Self, value, _window, cx| page.set_dictate(json!({ "engine": value }), cx),
            cx,
        );
        // What will transcribe, or what is missing (no key, no model yet).
        let status = match answer["engine"]["problem"]["message"].as_str() {
            // The Hex row under this one says what is missing.
            Some(_) if engine == "hex" => String::new(),
            Some(message) => match answer["engine"]["problem"]["code"].as_str() {
                // The key row right under this one takes it.
                Some("noKey" | "keyUnreadable") => String::new(),
                _ => ghostex_i18n::tr_sent(message),
            },
            None if engine == "superwhisper" => {
                ghostex_i18n::tr("Transcribes with Superwhisper, in the language, tone and vocabulary set in Superwhisper.").to_string()
            }
            None => match answer["engine"]["label"].as_str() {
                Some(label) => ghostex_i18n::tr_args("Transcribes with {label}.", &[("label", &label)]),
                None => String::new(),
            },
        };
        let description = if status.is_empty() {
            subtitle
        } else {
            format!("{}\n{status}", ghostex_i18n::tr(&subtitle))
        };
        setting_row(
            p,
            ENGINE,
            RowSpec::new(title)
                .description(description)
                .coming(self.dictate.unread()),
            None,
            control,
            cx,
        )
    }

    fn language_row(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (title, subtitle, _) = Self::catalog_row(LANGUAGE)?;
        let answer = self.dictate.answer.clone().unwrap_or_default();
        // Superwhisper dictates in its own language setting.
        if answer["settings"]["engine"] == "superwhisper" {
            return None;
        }
        let options: Vec<SettingOption> = answer["languages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|language| {
                Some(SettingOption {
                    label: language["label"].as_str()?.to_string(),
                    value: language["code"].as_str()?.to_string(),
                })
            })
            .collect();
        let value = answer["settings"]["language"]
            .as_str()
            .unwrap_or("auto")
            .to_string();
        let control = settings_select(
            self,
            p,
            "dictate-language",
            &options,
            &value,
            None,
            false,
            None,
            |page: &mut Self, value, _window, cx| {
                page.set_dictate(json!({ "language": value }), cx)
            },
            window,
            cx,
        );
        Some(setting_row(
            p,
            LANGUAGE,
            RowSpec::new(title)
                .description(subtitle)
                .dependent()
                .coming(self.dictate.unread()),
            None,
            control,
            cx,
        ))
    }

    /// The saved Dictate chord (`hotkeys.toggleDictation`), the default when none is saved.
    fn dictate_chord(&self, cx: &gpui::App) -> String {
        self.store
            .read(cx)
            .value("hotkeys")
            .get(DICTATE_HOTKEY_ID)
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| DEFAULT_CHORD.to_string())
    }

    fn hotkey_row(&mut self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        let (title, subtitle, _) = Self::catalog_row(HOTKEY).unwrap_or_default();
        let chord = self.dictate_chord(cx);
        let label = if chord.trim().is_empty() {
            "Not set".to_string()
        } else {
            format_hotkey_label(&chord)
        };
        let control = h_flex()
            .flex_wrap()
            .justify_end()
            .gap(px(8.0))
            .items_center()
            .child(
                div()
                    .when(!crate::hotkey_label::is_spaced_label(&label), |cap| {
                        cap.px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(hsla(p.hairline))
                            .bg(hsla(p.foreground_alpha(0.05)))
                    })
                    .text_size(px(13.0))
                    .text_color(hsla(p.foreground))
                    .child(crate::app::window::native_modal_kit::tr_text(label)),
            )
            .child(settings_button(
                p,
                "dictate-hotkey-change",
                "Change…",
                None,
                ButtonVariant::Outline,
                false,
                None,
                |page: &mut Self, _window, cx| {
                    page.store.update(cx, |store, cx| {
                        store.set_active_tab(SettingsTabId::Hotkeys, cx)
                    });
                },
                cx,
            ))
            .into_any_element();
        let conflict = input_source_conflict(&self.store, cx)
            && chord.trim().eq_ignore_ascii_case(DEFAULT_CHORD);
        let description = if conflict {
            format!(
                "{}\n{}",
                ghostex_i18n::tr(&subtitle),
                ghostex_i18n::tr_args(
                    "macOS uses {hotkey} to switch input sources, so it never reaches Ghostex. Pick {other} in Hotkeys, or turn the input source shortcut off in System Settings > Keyboard > Keyboard Shortcuts.",
                    &[
                        ("hotkey", &format_hotkey_label(DEFAULT_CHORD)),
                        ("other", &format_hotkey_label(MAC_FALLBACK_CHORD))
                    ]
                )
            )
        } else {
            subtitle
        };
        setting_row(
            p,
            HOTKEY,
            RowSpec::new(title).description(description),
            None,
            control,
            cx,
        )
    }

    fn hotkey_mode_row(&mut self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        let (title, subtitle, options) = Self::catalog_row(HOTKEY_MODE).unwrap_or_default();
        let values = self.store.read(cx).values();
        let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
        let value = values.choice(HOTKEY_MODE, &allowed);
        let control = settings_segmented(
            p,
            "dictate-hotkey-mode",
            &options,
            Some(value.as_str()),
            |page: &mut Self, value, _window, cx| {
                page.store.update(cx, |store, cx| {
                    store.update_setting(HOTKEY_MODE, json!(value), cx)
                });
            },
            cx,
        );
        setting_row(
            p,
            HOTKEY_MODE,
            RowSpec::new(title).description(subtitle),
            None,
            control,
            cx,
        )
    }

    fn microphone_row(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (title, subtitle, _) = Self::catalog_row(MICROPHONE).unwrap_or_default();
        let saved = self.store.read(cx).values().string(MICROPHONE);
        let devices = self.store.read(cx).host_payload("dictateDevices").cloned();
        let default_name = devices
            .as_ref()
            .and_then(|devices| devices["defaultMicrophone"].as_str())
            .map(str::to_string);
        let mut options = vec![SettingOption {
            label: match &default_name {
                Some(name) => ghostex_i18n::tr_args("System default ({name})", &[("name", &name)]),
                None => ghostex_i18n::tr("System default").to_string(),
            },
            value: String::new(),
        }];
        let names: Vec<String> = devices
            .as_ref()
            .and_then(|devices| devices["microphones"].as_array())
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        for name in &names {
            options.push(SettingOption {
                label: name.clone(),
                value: name.clone(),
            });
        }
        if !saved.is_empty() && devices.is_some() && !names.contains(&saved) {
            options.push(SettingOption {
                label: ghostex_i18n::tr_args(
                    "{name} (not connected: the default is used)",
                    &[("name", &saved)],
                ),
                value: saved.clone(),
            });
        }
        let control = settings_select(
            self,
            p,
            "dictate-microphone",
            Options::said(&options),
            &saved,
            None,
            false,
            None,
            |page: &mut Self, value, _window, cx| {
                page.store.update(cx, |store, cx| {
                    store.update_setting(MICROPHONE, json!(value), cx)
                });
            },
            window,
            cx,
        );
        let description = if self.dictate.machine.is_some() {
            format!(
                "{} {}",
                ghostex_i18n::tr(&subtitle),
                ghostex_i18n::tr(
                    "It is this computer's microphone, whichever computer transcribes."
                )
            )
        } else {
            subtitle
        };
        setting_row(
            p,
            MICROPHONE,
            RowSpec::new(title).description(description),
            None,
            control,
            cx,
        )
    }
}

/// The error card of the last change that failed (`DictateState::action_error`): Remove Hex, Hex
/// that didn't open (the app's own sentence, voice_agent/hex_open.rs `open_hex`), or a save
/// gxserver refused.
fn dictate_action_card(error: &str) -> RowCard {
    let card = |title: &'static str| row_card("dictate-action-error", RowCardTone::Error, title);
    if let Some(reason) = error.strip_prefix(hex::REMOVE_FAILED) {
        card("Hex wasn't removed").body(reason.to_string())
    } else if let Some(reason) = error.strip_prefix("Hex couldn't be opened: ") {
        card("Hex didn't open")
            .body("Open it from Applications.")
            .detail(Some(reason.to_string()))
    } else if error.starts_with("Hex couldn't be opened") || error.contains("can't open Hex") {
        card("Hex didn't open").body(error.to_string())
    } else {
        card("Couldn't change Dictate")
            .body("Ghostex couldn't save the change. Try it again.")
            .detail(Some(error.to_string()))
    }
}

/// Whether the app found that macOS takes Ctrl+Alt+Space for input sources (`dictateDevices`).
pub(crate) fn input_source_conflict(store: &Entity<SettingsStore>, cx: &gpui::App) -> bool {
    store
        .read(cx)
        .host_payload("dictateDevices")
        .and_then(|devices| devices["inputSourceConflict"].as_bool())
        .unwrap_or(false)
}

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod tests {
    use super::super::sync::tests::settings;
    use super::super::voice_agent::dictation_tab_view;
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn settings_of_another_computer_are_neither_shown_nor_kept(cx: &mut TestAppContext) {
        let (store, _host) = settings(cx);
        cx.update(gpui_component::init);
        let cx = cx.add_empty_window();
        let page = cx.update(|window, cx| dictation_tab_view(&store, window, cx));
        let Ok(page) = page.downcast::<VoiceAgentTab>() else {
            panic!("the Dictation page");
        };
        let answer = |engine: &str| json!({ "settings": { "engine": engine }, "hex": {} });
        page.update(cx, |page, cx| {
            page.dictate.machine = Some("B".to_string());
            page.take_dictate_answer(Some("A".to_string()), answer("openai"), cx);
            assert!(page.dictate.answer.is_none());
            assert!(last_answer::<Value>("dictation", Some("B"), "settings").is_none());

            page.take_dictate_answer(Some("B".to_string()), answer("xai"), cx);
            assert_eq!(page.dictate.answer, Some(answer("xai")));
        });
    }

    #[gpui::test]
    fn a_failed_save_the_page_cannot_show_is_a_notice(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        for closed in [false, true] {
            let (store, host) = settings(cx);
            let cx = cx.add_empty_window();
            let page = cx.update(|window, cx| dictation_tab_view(&store, window, cx));
            let Ok(page) = page.downcast::<VoiceAgentTab>() else {
                panic!("the Dictation page");
            };
            page.update(cx, |page, cx| {
                page.set_dictate(json!({ "engine": "openai" }), cx);
                page.dictate.machine = Some("B".to_string());
            });
            let asked = host.borrow_mut().asked.pop();
            let Some((path, reply)) = asked else {
                panic!("nothing was saved");
            };
            assert_eq!(path, "/api/setDictateSettings");
            if closed {
                drop(page);
                cx.run_until_parked();
            }
            cx.update(|_, cx| reply(Err("no answer".to_string()), cx));
            assert_eq!(host.borrow().told, ["This computer: no answer"]);
        }
    }

    #[gpui::test]
    fn the_answers_alone_give_the_rows_the_page_remembers(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (store, host) = settings(cx);
        let hex = |state: &str, more: Value| {
            let mut hex = json!({ "available": true, "state": state });
            let more = more.as_object().cloned().unwrap_or_default();
            hex.as_object_mut().unwrap().extend(more);
            hex
        };
        let models = json!([{ "id": "a", "name": "A" }]);
        let ready = hex("ready", json!({ "models": models }));
        let problem = json!({ "models": models, "problem": { "message": "No microphone" } });
        let superwhisper = json!({ "available": true });
        for (engine, hex, superwhisper) in [
            ("hex", ready.clone(), json!({})),
            ("hex", hex("ready", problem), json!({})),
            ("hex", hex("ready", json!({})), json!({})),
            (
                "hex",
                hex("ready", json!({ "models": models, "setupPercent": 40 })),
                json!({}),
            ),
            ("hex", hex("notRunning", json!({})), superwhisper.clone()),
            ("hex", hex("notInstalled", json!({})), json!({})),
            (
                "hex",
                json!({ "available": false, "state": "unsupported" }),
                json!({}),
            ),
            ("openai", ready.clone(), json!({})),
            ("xai", hex("notInstalled", json!({})), superwhisper.clone()),
            ("superwhisper", json!({ "available": false }), superwhisper),
        ] {
            let answer = json!({
                "settings": { "engine": engine }, "hex": hex, "superwhisper": superwhisper,
            });
            let removable = json!({ "removableBytes": 5 });
            super::super::super::fields::forget_answers();
            let window = cx.add_empty_window();
            let page = window.update(|window, cx| dictation_tab_view(&store, window, cx));
            let Ok(page) = page.downcast::<VoiceAgentTab>() else {
                panic!("the Dictation page");
            };
            host.borrow_mut().asked.clear();
            page.update(window, |page, cx| {
                page.take_dictate_answer(None, answer.clone(), cx)
            });
            let mut answered = vec![(shape::SHAPE, json!({}), Some(answer.clone()))];
            if let Some((path, params)) = shape::next_read(&answered) {
                let (asked, reply) = host.borrow_mut().asked.pop().expect("Remove Hex is asked");
                assert_eq!(asked, path);
                window.update(|_, cx| reply(Ok(removable.clone()), cx));
                answered.push((path, params, Some(removable)));
            }
            assert!(host.borrow().asked.is_empty() && shape::next_read(&answered).is_none());
            window.update(|window, cx| {
                page.update(cx, |page, cx| {
                    let p = page.store.read(cx).palette();
                    page.dictate_rows(&p, &|_| true, window, cx);
                });
            });
            let shape = shape::shape(&answered);
            assert_eq!(shape.len(), 6);
            store.read_with(window, |store, _| {
                for (list, rows) in shape {
                    assert_eq!(store.skeleton_rows(list, 99), rows, "{list}: {answer}");
                }
            });
        }
        // An older gxserver refuses, and one without a picked engine says so.
        for nothing in [None, Some(Value::Null)] {
            let answered = [(shape::SHAPE, json!({}), nothing)];
            assert!(shape::next_read(&answered).is_none() && shape::shape(&answered).is_empty());
        }
    }
}
