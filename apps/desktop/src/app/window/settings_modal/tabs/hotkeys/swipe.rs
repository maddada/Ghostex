//! The Hotkeys page's Swipe and scroll group: which keys are held to move around Flow, along a lane
//! with a mouse wheel, and between Spaces (packages/settings-catalog/src/swipe_keys.rs). Two rows
//! never get the same keys: the one asked for them says who has them and keeps its own.
use super::super::super::super::native_modal_kit::{NoticeAction, bind_press};
use super::super::super::catalog::{section_def, settings_catalog};
use super::super::super::fields::{
    PageAction, RowCardTone, RowSpec, row_card, select_field, with_row_card,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::search::{SectionSearch, should_show_setting};
use super::HotkeysTab;
use ghostex_settings_catalog::key_icons::is_key_word;
use ghostex_settings_catalog::{Platform, hotkey_label, swipe_keys};
use gpui::{AnyElement, Context, Window};
use serde_json::{Value, json};
use std::rc::Rc;

/// The keys a row was asked to take, and the row that has them.
pub(super) struct Refused {
    key: &'static str,
    value: String,
    taken_by: &'static str,
}

impl HotkeysTab {
    /// The rows a search and the switches of Flow and Spaces leave (`hidden`).
    pub(super) fn swipe_rows(
        &mut self,
        p: &SettingsPalette,
        result: &SectionSearch,
        hidden: &[&'static str],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let values = self.store.read(cx).values();
        let platform = Platform::current();
        let mut rows = Vec::new();
        let group = section_def(&swipe_keys::group(platform));
        for (key, row) in swipe_keys::SETTING_KEYS.into_iter().zip(group.settings) {
            if hidden.contains(&key) || !should_show_setting(result, key, None) {
                continue;
            }
            let spec = RowSpec::new(row.title)
                .description(row.subtitle)
                .keyed(&values, key);
            let reset: PageAction<Self> = Rc::new(move |page, _window, cx| {
                let default = settings_catalog().default_value(key);
                let default = default.and_then(Value::as_str).unwrap_or_default();
                page.take_swipe_keys(key, default.to_string(), cx);
            });
            // Each choice is its icons, then the keys in words, unless the icons are the words already.
            let mut options = row.options;
            for option in &mut options {
                if option.value != swipe_keys::OFF {
                    let icons = hotkey_label(&option.value, platform);
                    option.label = if icons.chars().all(is_key_word) {
                        icons
                    } else {
                        format!("{icons}  {}", option.label.replace('+', " "))
                    };
                }
            }
            let drawn = select_field(
                self,
                p,
                key,
                spec,
                Some(reset),
                &options,
                &swipe_keys::chosen(platform, key, |key| Some(values.string(key))),
                None,
                move |page: &mut Self, value, _window, cx| page.take_swipe_keys(key, value, cx),
                window,
                cx,
            );
            let refused = self.refused_swipe_keys.as_ref();
            let card = refused.filter(|refused| refused.key == key).map(|refused| {
                row_card(
                    "swipe-keys-taken",
                    RowCardTone::Warning,
                    "Those keys are taken",
                )
                .body(format!(
                    "{} already goes with \"{}\". Pick other keys here, or change that one first.",
                    hotkey_label(&refused.value, platform),
                    swipe_keys::title(refused.taken_by),
                ))
                .action(NoticeAction::secondary(
                    "Dismiss",
                    bind_press(cx, |page: &mut Self, _window, cx| {
                        page.refused_swipe_keys = None;
                        cx.notify();
                    }),
                ))
                .render(p)
            });
            rows.push(with_row_card(drawn, card));
        }
        rows
    }

    fn take_swipe_keys(&mut self, key: &'static str, value: String, cx: &mut Context<Self>) {
        let (values, hidden) = {
            let store = self.store.read(cx);
            (store.values(), store.general_search().hidden_keys.clone())
        };
        let taken_by = swipe_keys::taken_by(
            Platform::current(),
            key,
            &value,
            |other| !hidden.contains(&other),
            |other| Some(values.string(other)),
        );
        self.refused_swipe_keys = taken_by.map(|taken_by| Refused {
            key,
            value: value.clone(),
            taken_by,
        });
        if self.refused_swipe_keys.is_none() {
            self.store
                .update(cx, |store, cx| store.update_setting(key, json!(value), cx));
        }
        cx.notify();
    }

    /// Reset Hotkeys puts these back too.
    pub(super) fn reset_swipe_keys(&mut self, cx: &mut Context<Self>) {
        self.refused_swipe_keys = None;
        self.store.update(cx, |store, cx| {
            for key in swipe_keys::SETTING_KEYS {
                store.reset_setting(key, cx);
            }
        });
    }
}
