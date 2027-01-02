//! The General page: eleven rows in one card.

use super::super::super::native_modal_kit::*;
use super::super::catalog::{SettingOption, module, settings_catalog};
use super::super::fields::{FieldStates, SettingsPage, settings_segmented, settings_select};
use super::super::model::SettingsTabId;
use super::super::palette::SettingsPalette;
use super::super::store::{SettingsStore, SettingsValues, post_store_message};
use super::super::tabs::voice_agent::voice_choice;
use super::{PillKind, RowText, air_card, air_pill, air_row, air_switch_row};
use crate::app::gx_store::language_files::{self, LanguageFileStatus};
use ghostex_settings_catalog::permission_level::{
    PERMISSION_LEVEL_CONFIRMED_SETTING, PermissionLevel, computer_level, skip_confirmed,
};
use gpui::{
    AnyElement, Context, Div, Entity, IntoElement, ParentElement as _, Render, Stateful,
    Styled as _, Window, px,
};
use gpui_component::h_flex;
use serde_json::{Map, Value, json};

const LOOK: &str = "sidebarTheme";
const LANGUAGE: &str = ghostex_i18n::SETTING_KEY;
const TIME_FORMAT: &str = ghostex_i18n::clock::SETTING_KEY;
const NOTIFICATIONS: &str = "showMacOSAttentionNotifications";
const DONE_SOUND: &str = "completionSound";
const NEEDS_YOU_SOUND: &str = "needsYouSound";
const START_SERVER: &str = "startServerAtLogin";
const OPEN_APP: &str = "openAppAtLogin";
const RESUME: &str = "resumeSessionsAfterRestart";
const ARCHIVE: &str = "gxAirArchiveAfter";
const BIG: &str = "gxAirShowBig";
const PAGES: &str = "gxAirOpenPages";

pub(crate) struct AirGeneral {
    store: Entity<SettingsStore>,
    fields: FieldStates,
}

impl SettingsPage for AirGeneral {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

fn options(choices: &[(&str, &str)]) -> Vec<SettingOption> {
    choices
        .iter()
        .map(|(label, value)| SettingOption {
            label: label.to_string(),
            value: value.to_string(),
        })
        .collect()
}

/// Several settings one row stands for.
fn patch<const N: usize>(values: [(&str, Value); N]) -> Map<String, Value> {
    values
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect()
}

impl AirGeneral {
    pub(crate) fn new(store: Entity<SettingsStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self {
            store,
            fields: FieldStates::default(),
        }
    }

    fn save(&mut self, values: Map<String, Value>, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| {
            store.apply_patch(values, "settings:control", cx)
        });
    }

    fn set(&mut self, key: &str, value: Value, cx: &mut Context<Self>) {
        self.save(patch([(key, value)]), cx);
    }

    /// A row with a few choices side by side.
    fn sides(
        &mut self,
        p: &SettingsPalette,
        key: &'static str,
        text: RowText,
        choices: &[(&str, &str)],
        current: &str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let picked = choices
            .iter()
            .map(|(_, value)| *value)
            .find(|value| *value == current)
            .or(choices.first().map(|(_, value)| *value));
        let control = settings_segmented(
            p,
            key,
            &options(choices),
            picked,
            move |page: &mut Self, value, _, cx| page.set(key, json!(value), cx),
            cx,
        );
        air_row(p, key, None, text, Some(control))
    }

    /// A row with a list to pick from.
    fn list(
        &mut self,
        p: &SettingsPalette,
        key: &'static str,
        text: RowText,
        choices: &[SettingOption],
        current: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let control = self.select(p, key, choices, current, window, cx);
        air_row(p, key, None, text, Some(control))
    }

    fn select(
        &mut self,
        p: &SettingsPalette,
        key: &'static str,
        choices: &[SettingOption],
        current: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        settings_select(
            self,
            p,
            key,
            choices,
            current,
            Some(170.0),
            false,
            None,
            move |page: &mut Self, value, _, cx| page.set(key, json!(value), cx),
            window,
            cx,
        )
    }

    fn language_row(
        &mut self,
        p: &SettingsPalette,
        values: &SettingsValues,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let choices = settings_catalog().options(module::SETTINGS, "LANGUAGE_OPTIONS");
        let allowed: Vec<String> = choices.iter().map(|option| option.value.clone()).collect();
        let current = values.choice(LANGUAGE, &allowed);
        let control = self.select(p, LANGUAGE, &choices, &current, window, cx);
        let mut text = RowText::new("Language");
        let mut again = None;
        if let Some(status) = language_files::status() {
            text = text.line(language_files::status_text(&status));
            if matches!(status, LanguageFileStatus::Failed { .. }) {
                let press = bind_press(cx, |_: &mut Self, _, cx| {
                    language_files::try_again();
                    cx.notify();
                });
                again = Some(air_pill(
                    p,
                    "air-language-again",
                    "Try again",
                    None,
                    PillKind::Plain,
                    press,
                ));
            }
        }
        let end = h_flex()
            .items_center()
            .gap(px(10.0))
            .children(again)
            .child(control);
        air_row(p, LANGUAGE, None, text, Some(end.into_any_element()))
    }

    /// Skip permissions is what "don't ask" means, so turning this off goes the same way: Gx Max's
    /// notice and the computer's own prompt, once.
    fn set_ask(&mut self, ask: bool, values: &SettingsValues, cx: &mut Context<Self>) {
        if ask || skip_confirmed(values.map()) {
            let level = if ask {
                PermissionLevel::AskRisky
            } else {
                PermissionLevel::SkipPermissions
            };
            let confirmed = values.string(PERMISSION_LEVEL_CONFIRMED_SETTING);
            let confirmed = match confirmed.trim() {
                "" => chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                at => at.to_string(),
            };
            return self.save(level.preset_patch(&confirmed), cx);
        }
        self.store.update(cx, |store, cx| {
            store.request_mut().ask_to_skip = true;
            store.set_picked_machine(None, cx);
            store.set_active_tab(SettingsTabId::Permissions, cx);
        });
    }
}

impl Render for AirGeneral {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (p, values, look) = {
            let store = self.store.read(cx);
            (store.palette(), store.values(), store.appearance_mode())
        };
        let p = &p;
        let mut rows = vec![
            self.sides(
                p,
                LOOK,
                RowText::new("Look"),
                &[
                    ("Light", "plain-light"),
                    ("Dark", "dark-2"),
                    ("Automatic", "system"),
                ],
                if look == "plain-light" || look == "dark-2" {
                    &look
                } else {
                    "system"
                },
                cx,
            ),
            self.language_row(p, &values, window, cx),
            self.sides(
                p,
                TIME_FORMAT,
                RowText::new("Time format"),
                &[
                    ("1:30 PM", ghostex_i18n::clock::TWELVE_HOUR),
                    ("13:30", ghostex_i18n::clock::TWENTY_FOUR_HOUR),
                ],
                &values.string(TIME_FORMAT),
                cx,
            ),
        ];
        rows.push(air_switch_row(
            p,
            NOTIFICATIONS,
            RowText::new("Notifications").about("When a project needs you or is done"),
            values.bool(NOTIFICATIONS),
            |page: &mut Self, on, _, cx| {
                page.set(NOTIFICATIONS, json!(on), cx);
                if on {
                    let ask = json!({ "type": "requestMacOSNotificationPermission" });
                    post_store_message(&page.store.clone(), ask, cx);
                }
            },
            cx,
        ));
        let needs_you = values.string(NEEDS_YOU_SOUND);
        let done = values.string(DONE_SOUND) != "off";
        let sounds = done || !matches!(needs_you.as_str(), "off" | "same");
        rows.push(air_switch_row(
            p,
            DONE_SOUND,
            RowText::new("Sounds"),
            sounds,
            move |page: &mut Self, on, _, cx| {
                let sound = |sound: &str| json!(sound);
                let next = match on {
                    true => [
                        (DONE_SOUND, sound("two-tone-1")),
                        (NEEDS_YOU_SOUND, sound("same")),
                    ],
                    false => [(DONE_SOUND, sound("off")), (NEEDS_YOU_SOUND, sound("same"))],
                };
                page.save(patch(next), cx);
            },
            cx,
        ));
        if let Some((key, voices)) = voice_choice(&values) {
            let allowed: Vec<String> = voices.iter().map(|voice| voice.value.clone()).collect();
            let text = RowText::new("Voice").about("The one you hear when you press Talk");
            let voice = values.choice(key, &allowed);
            rows.push(self.list(p, key, text, &voices, &voice, window, cx));
        }
        rows.push(air_switch_row(
            p,
            OPEN_APP,
            RowText::new("Open when the computer starts").about("So work goes on by itself"),
            values.bool(START_SERVER) && values.bool(OPEN_APP),
            |page: &mut Self, on, _, cx| {
                let mut next = patch([(START_SERVER, json!(on)), (OPEN_APP, json!(on))]);
                if !on {
                    next.insert(RESUME.to_string(), json!(false));
                }
                page.save(next, cx);
            },
            cx,
        ));
        let asks = computer_level(values.map()) != PermissionLevel::SkipPermissions;
        let now = values.clone();
        rows.push(air_switch_row(
            p,
            "agentPermissionLevel",
            RowText::new("Ask me before anything big").about("Deleting, sending or spending"),
            asks,
            move |page: &mut Self, ask, _, cx| page.set_ask(ask, &now, cx),
            cx,
        ));
        let text =
            RowText::new("Archive quiet projects").about("They come back when you write to them");
        rows.push(self.list(
            p,
            ARCHIVE,
            text,
            &options(&super::ARCHIVE_CHOICES),
            &values.string(ARCHIVE),
            window,
            cx,
        ));
        rows.push(self.sides(
            p,
            BIG,
            RowText::new("Big picture").about("Each project has a ghost and an icon"),
            &[("Ghost", "ghost"), ("Icon", "icon")],
            &values.string(BIG),
            cx,
        ));
        rows.push(self.sides(
            p,
            PAGES,
            RowText::new("Open Live pages").about("A button on a page moves it to the other"),
            &[("Popup", "popup"), ("Beside the chat", "beside")],
            &values.string(PAGES),
            cx,
        ));
        air_card(p, rows)
    }
}
