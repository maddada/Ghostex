//! The rows that pick the keys held to swipe or turn a mouse wheel (packages/settings-catalog/src/swipe_keys.rs):
//! the Hotkeys page's Swipe and scroll group and the Flow page's Moving around group. No two of
//! them get the same keys, on whichever page they are: the one asked for them says who has them and
//! keeps its own.
use super::super::super::native_modal_kit::{NoticeAction, bind_press};
use super::super::catalog::{section_def, settings_catalog};
use super::super::fields::{
    PageAction, RowCardTone, RowSpec, SettingsPage, row_card, select_field, with_row_card,
};
use super::super::palette::SettingsPalette;
use super::super::search::{SectionSearch, should_show_setting};
use ghostex_settings_catalog::key_icons::is_key_word;
use ghostex_settings_catalog::rows::Section;
use ghostex_settings_catalog::{Platform, hotkey_label, swipe_keys};
use gpui::{AnyElement, Context, Window};
use serde_json::{Value, json};
use std::rc::Rc;

/// The keys a row was asked to take, and the row that has them.
pub(crate) struct Refused {
    key: &'static str,
    value: String,
    taken_by: &'static str,
}

/// A Settings page with rows of these keys.
pub(crate) trait SwipeKeysPage: SettingsPage {
    fn refused_swipe_keys(&mut self) -> &mut Option<Refused>;

    /// The rows of `group` a search and the switches of Flow and Spaces leave (`hidden`).
    fn swipe_rows(
        &mut self,
        group: &Section,
        p: &SettingsPalette,
        result: &SectionSearch,
        hidden: &[&'static str],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let values = self.settings_store().read(cx).values();
        let platform = Platform::current();
        let mut rows = Vec::new();
        for row in section_def(group).settings {
            let Some(key) = swipe_keys::SETTING_KEYS
                .into_iter()
                .find(|key| *key == row.key)
            else {
                continue;
            };
            if hidden.contains(&key) || !should_show_setting(result, key, None) {
                continue;
            }
            let spec = RowSpec::new(row.title)
                .description(row.subtitle)
                .keyed(&values, key);
            let reset: PageAction<Self> = Rc::new(move |page, _window, cx| {
                page.reset_swipe_keys(key, cx);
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
            let refused = self.refused_swipe_keys().as_ref();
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
                        *page.refused_swipe_keys() = None;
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
            let store = self.settings_store().read(cx);
            (store.values(), store.general_search().hidden_keys.clone())
        };
        let taken_by = swipe_keys::taken_by(
            Platform::current(),
            key,
            &value,
            |other| !hidden.contains(&other),
            |other| Some(values.string(other)),
        );
        let free = taken_by.is_none();
        *self.refused_swipe_keys() = taken_by.map(|taken_by| Refused {
            key,
            value: value.clone(),
            taken_by,
        });
        if free {
            let store = self.settings_store().clone();
            store.update(cx, |store, cx| store.update_setting(key, json!(value), cx));
        }
        cx.notify();
    }

    /// Puts `key` back to its default, unless another row holds those keys now.
    fn reset_swipe_keys(&mut self, key: &'static str, cx: &mut Context<Self>) {
        let default = settings_catalog().default_value(key);
        let default = default.and_then(Value::as_str).unwrap_or_default();
        self.take_swipe_keys(key, default.to_string(), cx);
    }
}
