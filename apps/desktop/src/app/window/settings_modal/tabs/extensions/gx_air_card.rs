//! Gx Air's own settings, right under its card (Settings > Extensions > Beta) while it is on.

use gpui::{AnyElement, Context, IntoElement as _, Window};
use serde_json::{Value, json};

use super::super::super::air::ARCHIVE_CHOICES;
use super::super::super::catalog::SettingOption;
use super::super::super::fields::{RowSpec, segmented_field, select_field, settings_section};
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
    page: &mut ExtensionsTab,
    p: &SettingsPalette,
    values: &SettingsValues,
    window: &mut Window,
    cx: &mut Context<ExtensionsTab>,
) -> Option<AnyElement> {
    let mut rows = Vec::from(CHOICES.map(|choice| {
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
    }));
    let archive = "gxAirArchiveAfter";
    let days = ARCHIVE_CHOICES.map(|(label, value)| SettingOption {
        label: label.to_string(),
        value: value.to_string(),
    });
    let saved = values.map().get(archive).and_then(Value::as_str);
    rows.push(select_field(
        page,
        p,
        archive,
        RowSpec::new("Archive quiet projects")
            .subtitle("How long after your last message a project goes under Archived.")
            .dependent(),
        None,
        &days,
        saved.unwrap_or("3"),
        None,
        move |page, value, _, cx| {
            page.store.update(cx, |store, cx| {
                store.update_setting(archive, json!(value), cx)
            });
        },
        window,
        cx,
    ));
    settings_section(p, "", None, None, rows).map(|rows| rows.into_any_element())
}
