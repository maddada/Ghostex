//! Every single setting and Settings page by name, for the search: the Settings catalog's rows,
//! each with the page that shows it. The rows a feature that is off hides are left out, as in
//! Settings itself.

use std::collections::HashSet;
use std::sync::OnceLock;

use ghostex_settings_catalog::{
    availability, built_in_extensions, default_value, extra_pages, general_navigation,
    general_sections, power_user_flags, reset_value, Platform, Section, DEVICES_PAGES,
    GENERAL_GROUPS, J,
};
use serde_json::Value;

use super::data::QuickAccessData;
use super::names::Name;
use super::text::HotkeyPlatform;
use crate::text_search::fold_into;

pub(crate) struct SettingName {
    /// The setting's key, or empty for a page.
    pub(crate) key: &'static str,
    pub(crate) page: &'static str,
    pub(crate) title: Name,
    /// The page's name.
    pub(crate) detail: String,
    /// The words it is found by besides its title: what it does, its choices and its keywords.
    pub(crate) extra: String,
}

/// The page that shows a General section: its id and name.
fn general_page(section: &Section) -> Option<(&'static str, &'static str)> {
    if section.id == "theming" {
        return Some(("theme", section.title));
    }
    let group = GENERAL_GROUPS
        .iter()
        .find(|group| group.sections.contains(&section.id))?;
    if group.id == "appearance" {
        return Some((section.id, section.title));
    }
    let title = general_navigation()
        .into_iter()
        .find(|item| item.id == group.id)
        .map_or(group.title, |item| item.title);
    Some((group.id, title))
}

fn build(platform: Platform) -> Vec<SettingName> {
    let mut settings: Vec<SettingName> = Vec::new();
    let mut pages: Vec<(&'static str, String)> = Vec::new();
    let mut add = |page: &'static str, page_title: String, section: &Section| {
        for row in &section.settings {
            let mut words = row.subtitle.clone();
            for part in row
                .keywords
                .iter()
                .copied()
                .chain(row.options.iter().map(|option| option.label.as_str()))
            {
                words.push('\n');
                words.push_str(part);
            }
            let mut extra = String::new();
            fold_into(&words, &mut extra);
            settings.push(SettingName {
                key: row.key,
                page,
                title: Name::new(&row.title),
                detail: page_title.clone(),
                extra,
            });
        }
        if !pages.iter().any(|(id, _)| *id == page) {
            pages.push((page, page_title));
        }
    };
    for section in &general_sections(platform) {
        if let Some((page, title)) = general_page(section) {
            add(page, title.to_string(), section);
        }
    }
    for page in &extra_pages(platform) {
        for section in &page.sections {
            let devices = (page.id == "remote" && section.id != "yourComputers")
                .then(|| DEVICES_PAGES.iter().find(|(id, _)| *id == section.id))
                .flatten();
            match devices {
                Some((id, title)) => add(id, format!("{} › {title}", page.title), section),
                None => add(page.id, page.title.to_string(), section),
            }
        }
    }
    if !pages.iter().any(|(id, _)| *id == "hotkeys") {
        pages.push(("hotkeys", "Hotkeys".to_string()));
    }
    let order = |page: &str| {
        ghostex_settings_catalog::SETTINGS_PAGES
            .iter()
            .position(|id| *id == page)
            .unwrap_or(usize::MAX)
    };
    pages.sort_by_key(|(id, _)| order(id));
    pages
        .into_iter()
        .map(|(page, title)| SettingName {
            key: "",
            page,
            title: Name::new(&title),
            detail: "Settings page".to_string(),
            extra: String::new(),
        })
        .chain(settings)
        .collect()
}

fn catalog(platform: HotkeyPlatform) -> &'static [SettingName] {
    static BUILT: [OnceLock<Vec<SettingName>>; 3] = [const { OnceLock::new() }; 3];
    let (slot, platform) = match platform {
        HotkeyPlatform::Mac => (0, Platform::MacOs),
        HotkeyPlatform::Windows => (1, Platform::Windows),
        HotkeyPlatform::Linux => (2, Platform::Linux),
    };
    BUILT[slot].get_or_init(|| build(platform))
}

/// The settings and pages Settings shows now, pages first.
pub(crate) fn shown_settings(data: &QuickAccessData) -> Vec<&'static SettingName> {
    let settings = data.settings();
    // A setting that was never saved holds its default, as in Settings.
    let value = |key: &str| match &settings[key] {
        Value::Null => default_value(key).map_or(Value::Null, J::to_value),
        saved => saved.clone(),
    };
    let flag = |key: &str| value(key).as_bool();
    let read = |key: &str| match value(key) {
        Value::Null => None,
        Value::String(text) => Some(text),
        other => Some(other.to_string()),
    };
    let is_modified = |key: &str| {
        reset_value(key).is_some_and(|default| match (value(key), default.to_value()) {
            (Value::Number(saved), Value::Number(default)) => saved.as_f64() != default.as_f64(),
            (saved, default) => saved != default,
        })
    };
    let platform = match data.platform() {
        HotkeyPlatform::Mac => Platform::MacOs,
        HotkeyPlatform::Windows => Platform::Windows,
        HotkeyPlatform::Linux => Platform::Linux,
    };
    let mut hidden: HashSet<&'static str> = built_in_extensions::hidden_setting_keys_with(flag)
        .into_iter()
        .collect();
    hidden.extend(availability::hidden_row_keys(platform, read));
    // SEE-ALSO: `refresh_search` in apps/desktop/src/app/window/settings_modal/store.rs, which
    // hides the same rows from the Settings search a row found here opens.
    hidden.extend(
        power_user_flags::hidden_keys(
            power_user_flags::level_is_advanced(&value),
            platform,
            &is_modified,
            &read,
        )
        .into_iter()
        .filter(|key| !power_user_flags::found_by_search(key)),
    );
    if flag("keepAwakeAlways") == Some(true) && flag("keepAwakePreventLidSleep") != Some(true) {
        hidden.insert("keepAwakeWhileWorkingSessions");
    }
    if flag("keepAwakeScreenUnlocked") == Some(true) {
        hidden.insert("keepAwakeAllowDisplaySleep");
    }
    let mut hidden_pages: HashSet<&'static str> = HashSet::new();
    let mut shown_pages: HashSet<&'static str> = HashSet::new();
    catalog(data.platform())
        .iter()
        .filter(|setting| {
            if !setting.key.is_empty() && hidden.contains(setting.key) {
                return false;
            }
            if shown_pages.contains(setting.page) {
                return true;
            }
            if hidden_pages.contains(setting.page) {
                return false;
            }
            let shown = built_in_extensions::page_available_on(setting.page, platform)
                && built_in_extensions::page_shown_with(setting.page, flag);
            if shown {
                shown_pages.insert(setting.page);
            } else {
                hidden_pages.insert(setting.page);
            }
            shown
        })
        .collect()
}
