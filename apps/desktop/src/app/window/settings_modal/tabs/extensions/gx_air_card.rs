//! Gx Air's own settings, right under its card (Settings > Extensions > Beta) while it is on.

use gpui::{AnyElement, Context, IntoElement as _};
use serde_json::{Value, json};

use super::super::super::catalog::SettingOption;
use super::super::super::fields::{RowSpec, segmented_field, settings_section};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::SettingsValues;
use super::ExtensionsTab;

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

pub(super) fn gx_air_choices(
    p: &SettingsPalette,
    values: &SettingsValues,
    cx: &mut Context<ExtensionsTab>,
) -> Option<AnyElement> {
    let rows = CHOICES.map(|choice| {
        let key = choice.key;
        let options = choice.options.map(|(label, value)| SettingOption {
            label: label.to_string(),
            value: value.to_string(),
        });
        let [(_, first), (_, second)] = choice.options;
        let saved = values.map().get(key).and_then(Value::as_str);
        let selected = if saved == Some(second) { second } else { first };
        segmented_field(
            p,
            key,
            RowSpec::new(choice.label)
                .subtitle(choice.subtitle)
                .dependent(),
            None,
            &options,
            Some(selected),
            None,
            move |page: &mut ExtensionsTab, value, _, cx| {
                page.store
                    .update(cx, |store, cx| store.update_setting(key, json!(value), cx));
            },
            cx,
        )
    });
    settings_section(p, "", None, None, rows.into()).map(|rows| rows.into_any_element())
}
