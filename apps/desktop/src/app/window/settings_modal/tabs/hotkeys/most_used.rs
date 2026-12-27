//! Most used, the category Settings > Hotkeys opens on (CDXC:Settings 2026-12-27 DECISION at
//! `EVERYDAY_HOTKEY_IDS` in packages/settings-catalog/src/hotkeys.rs): the everyday hotkeys in one
//! list, joined by the ones the user changed and the ones that share their keys with another. The
//! other categories are the rows under it in the rail (rail.rs).
use super::{HotkeyRowSpec, HotkeysTab};
use ghostex_settings_catalog::hotkeys::EVERYDAY_HOTKEY_IDS;
use ghostex_settings_catalog::{Platform, swipe_keys};
use gpui::Context;

impl HotkeysTab {
    /// Whether Most used lists `spec`: an everyday hotkey, one the user changed (a cleared one
    /// too), or one that shares its keys with another.
    pub(super) fn in_most_used(&self, spec: &HotkeyRowSpec) -> bool {
        let HotkeyRowSpec::Hotkey {
            def_idx,
            value,
            original,
            duplicate,
            terminal_section,
            ..
        } = spec
        else {
            return false;
        };
        let everyday = !terminal_section
            && EVERYDAY_HOTKEY_IDS.contains(&self.definitions[*def_idx].id.as_str());
        everyday || value != original || *duplicate
    }

    /// Its order: the everyday hotkeys as the catalog lists them, then the rest as the
    /// page's sections do.
    pub(super) fn sort_most_used(&self, specs: &mut [HotkeyRowSpec]) {
        specs.sort_by_key(|spec| match spec {
            HotkeyRowSpec::Hotkey { def_idx, .. } => EVERYDAY_HOTKEY_IDS
                .iter()
                .position(|id| *id == self.definitions[*def_idx].id)
                .unwrap_or(EVERYDAY_HOTKEY_IDS.len()),
            _ => EVERYDAY_HOTKEY_IDS.len(),
        });
    }

    /// The Swipe and scroll group has a row the user changed.
    pub(super) fn swipe_keys_changed(&self, cx: &Context<Self>) -> bool {
        let store = self.store.read(cx);
        swipe_keys::group(Platform::current())
            .settings
            .iter()
            .any(|row| store.is_modified(row.key))
    }
}
