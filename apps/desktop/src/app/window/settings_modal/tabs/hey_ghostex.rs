//! Settings › Dictation › Hey Ghostex: the switch, and saying the name three times again. Both open
//! the setup (window/hey_ghostex_setup_modal.rs); only a finished setup turns it on.
//!
//! This computer's own setting: another computer's microphone is not ours to open.

use super::super::fields::{
    ButtonVariant, CONTROL_LANE_WIDTH, HotkeyRecorder, HotkeyRecorderHost, RowCardTone, RowSpec,
    hotkey_recorder_field, normalize_hotkey_text, row_card, setting_row, settings_button,
    settings_segmented, toggle_field_with, with_row_card,
};
use super::super::palette::SettingsPalette;
use super::super::store::store_host_message;
use super::hey_ghostex_shortcut;
use super::voice_agent::VoiceAgentTab;
use ghostex_settings_catalog::help::{
    HEY_GHOSTEX_PAUSE, HEY_GHOSTEX_PICKED_WAIT, HEY_GHOSTEX_SETTING as SETTING,
    HEY_GHOSTEX_SHORTCUT,
};
use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, div, px};
use serde_json::json;

const SET_UP_AGAIN: &str = "heyGhostexSetup";
const SHORTCUT_ON: &str = "heyGhostexShortcutOn";
const SHORTCUT: &str = "heyGhostexShortcut";

impl HotkeyRecorderHost for VoiceAgentTab {
    fn hotkey_recorder(&mut self) -> &mut HotkeyRecorder {
        &mut self.recorder
    }

    fn hotkey_recorded(&mut self, id: &str, hotkey: String, cx: &mut Context<Self>) {
        let (id, hotkey) = (id.to_string(), normalize_hotkey_text(&hotkey));
        self.store
            .update(cx, |store, cx| store.update_setting(&id, json!(hotkey), cx));
    }
}

impl VoiceAgentTab {
    pub(super) fn hey_ghostex_rows(
        &mut self,
        p: &SettingsPalette,
        visible: &dyn Fn(&str) -> bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let on = self.store.read(cx).values().bool(SETTING);
        if visible(SETTING) {
            let (title, subtitle, _) = Self::catalog_row(SETTING).unwrap_or_default();
            rows.push(toggle_field_with(
                p,
                SETTING,
                RowSpec::new(title).description(subtitle),
                on,
                None,
                |page: &mut Self, on, _window, cx| {
                    if on {
                        page.set_up_hey_ghostex(false, cx);
                    } else {
                        page.store.update(cx, |store, cx| {
                            store.update_setting(SETTING, json!(false), cx)
                        });
                    }
                },
                cx,
            ));
        }
        self.hey_ghostex_shortcut_rows(p, visible, &mut rows, cx);
        // Both are about talking, which a card opened by its shortcut takes too.
        if on || self.store.read(cx).values().bool(SHORTCUT_ON) {
            for (key, _) in [HEY_GHOSTEX_PAUSE, HEY_GHOSTEX_PICKED_WAIT] {
                if visible(key) {
                    rows.push(self.hey_ghostex_wait_row(p, key, cx));
                }
            }
        }
        if on && visible(SET_UP_AGAIN) {
            let (title, subtitle, _) = Self::catalog_row(SET_UP_AGAIN).unwrap_or_default();
            let button = settings_button(
                p,
                "hey-ghostex-set-up-again",
                "Say it again",
                None,
                ButtonVariant::Outline,
                false,
                None,
                |page: &mut Self, _window, cx| page.set_up_hey_ghostex(true, cx),
                cx,
            );
            rows.push(setting_row(
                p,
                SET_UP_AGAIN,
                RowSpec::new(format!("\u{21b3} {title}")).description(subtitle),
                None,
                button,
                cx,
            ));
        }
        rows
    }

    /// How long it waits before it goes on by itself.
    fn hey_ghostex_wait_row(
        &mut self,
        p: &SettingsPalette,
        key: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (title, subtitle, options) = Self::catalog_row(key).unwrap_or_default();
        let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
        let value = self.store.read(cx).values().choice(key, &allowed);
        let control = settings_segmented(
            p,
            key,
            &options,
            Some(value.as_str()),
            move |page: &mut Self, value, _window, cx| {
                page.store
                    .update(cx, |store, cx| store.update_setting(key, json!(value), cx));
            },
            cx,
        );
        setting_row(
            p,
            key,
            RowSpec::new(title).description(subtitle).dependent(),
            None,
            control,
            cx,
        )
    }

    /// CDXC:HeyGhostex 2026-12-26 DECISION: User (Q3006): "when we enable it we need to show that it can be changed right there so they click to change it in that same settings please (not even have to switch the place they are in settings)". So it is here and not on the Hotkeys page.
    fn hey_ghostex_shortcut_rows(
        &mut self,
        p: &SettingsPalette,
        visible: &dyn Fn(&str) -> bool,
        rows: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let on = self.store.read(cx).values().bool(SHORTCUT_ON);
        if visible(SHORTCUT_ON) {
            let (title, subtitle, _) = Self::catalog_row(SHORTCUT_ON).unwrap_or_default();
            rows.push(toggle_field_with(
                p,
                SHORTCUT_ON,
                RowSpec::new(title).description(subtitle),
                on,
                None,
                |page: &mut Self, on, _window, cx| {
                    page.store.update(cx, |store, cx| {
                        store.update_setting(SHORTCUT_ON, json!(on), cx)
                    });
                },
                cx,
            ));
        }
        if on && visible(SHORTCUT) {
            let (title, subtitle, _) = Self::catalog_row(SHORTCUT).unwrap_or_default();
            let shown = |chord: &str| {
                let platform = ghostex_settings_catalog::Platform::current();
                ghostex_settings_catalog::platform_hotkey(SHORTCUT, chord, platform).to_string()
            };
            let saved = self.store.read(cx).value(SHORTCUT);
            let chord = shown(saved.as_str().unwrap_or(HEY_GHOSTEX_SHORTCUT));
            let refused = hey_ghostex_shortcut::refused();
            let original = shown(HEY_GHOSTEX_SHORTCUT);
            let field =
                hotkey_recorder_field(self, p, SHORTCUT, &chord, &original, refused.is_some(), cx);
            let control = div()
                .w(px(CONTROL_LANE_WIDTH))
                .max_w_full()
                .child(field)
                .into_any_element();
            let row = setting_row(
                p,
                SHORTCUT,
                RowSpec::new(title).description(subtitle).dependent(),
                None,
                control,
                cx,
            );
            let card = refused.map(|refused| {
                let (title, body) = refused.words();
                row_card("hey-ghostex-shortcut-refused", RowCardTone::Warning, title)
                    .body(body)
                    .render(p)
            });
            rows.push(with_row_card(row, card));
        }
    }

    fn set_up_hey_ghostex(&mut self, again: bool, cx: &mut Context<Self>) {
        let mode = if again { "again" } else { "on" };
        let open = json!({ "type": "open", "modal": "heyGhostexSetup", "mode": mode });
        store_host_message(&self.store, open, cx);
    }
}
