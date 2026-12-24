//! Settings › Dictation › Hey Ghostex: the switch, and saying the name three times again. Both open
//! the setup (window/hey_ghostex_setup_modal.rs); only a finished setup turns it on.
//!
//! This computer's own setting: another computer's microphone is not ours to open.

use super::super::fields::{
    ButtonVariant, RowSpec, setting_row, settings_button, toggle_field_with,
};
use super::super::palette::SettingsPalette;
use super::super::store::store_host_message;
use super::voice_agent::VoiceAgentTab;
use ghostex_settings_catalog::help::HEY_GHOSTEX_SETTING as SETTING;
use gpui::{AnyElement, Context};
use serde_json::json;

const SET_UP_AGAIN: &str = "heyGhostexSetup";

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

    fn set_up_hey_ghostex(&mut self, again: bool, cx: &mut Context<Self>) {
        let mode = if again { "again" } else { "on" };
        let open = json!({ "type": "open", "modal": "heyGhostexSetup", "mode": mode });
        store_host_message(&self.store, open, cx);
    }
}
