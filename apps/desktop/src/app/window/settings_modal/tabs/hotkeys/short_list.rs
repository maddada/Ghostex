//! What Settings > Hotkeys opens on (CDXC:Settings 2026-12-27 DECISION at `EVERYDAY_HOTKEY_IDS` in
//! packages/settings-catalog/src/hotkeys.rs): the everyday hotkeys in one list, joined by the ones
//! the user changed and the ones that share their keys with another, then Show all hotkeys. Show all
//! is kept with the page's other folds in the store, so the page is measured again when it changes.
use super::super::super::fields::{ButtonVariant, settings_button};
use super::super::super::model::SettingsTabId;
use super::super::super::palette::SettingsPalette;
use super::super::super::search::SectionSearch;
use super::{HotkeyRowSpec, HotkeysTab};
use ghostex_settings_catalog::hotkeys::EVERYDAY_HOTKEY_IDS;
use ghostex_settings_catalog::{Platform, swipe_keys};
use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _};
use gpui_component::h_flex;

const TAB: SettingsTabId = SettingsTabId::Hotkeys;
/// The anchor of the Show fewer row, which Show all hotkeys scrolls to.
pub(super) const FULL_LIST_ANCHOR: &str = "hotkeysFullList";
pub(super) const SHORT_LIST_ANCHOR: &str = "hotkeysMostUsed";
pub(super) const SHORT_LIST_TITLE: &str = "Most used";

impl HotkeysTab {
    /// Whether the page shows every hotkey: Show all hotkeys was pressed, or a rail row or a link
    /// asked for one of the sections only the full page has.
    pub(super) fn shows_all(
        &mut self,
        searches: &[(String, String, SectionSearch)],
        cx: &mut Context<Self>,
    ) -> bool {
        self.store.update(cx, |store, _| {
            let asked = store.tracker(TAB).borrow().pending_scroll.clone();
            if asked.is_some_and(|asked| searches.iter().any(|(id, _, _)| *id == asked)) {
                store.open_advanced_fold(TAB);
            }
            store.advanced_fold_open(TAB)
        })
    }

    /// Whether the short list shows `spec`: an everyday hotkey, one the user changed (a cleared one
    /// too), or one that shares its keys with another.
    pub(super) fn in_short_list(&self, spec: &HotkeyRowSpec) -> bool {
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

    /// The short list's order: the everyday hotkeys as the catalog lists them, then the rest as the
    /// page's sections do.
    pub(super) fn sort_short_list(&self, specs: &mut [HotkeyRowSpec]) {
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

    /// Show all hotkeys (`count` of them), or Show fewer on the full page.
    pub(super) fn show_all_button(
        &mut self,
        p: &SettingsPalette,
        all: bool,
        count: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = if all {
            ghostex_i18n::tr("Show fewer").to_string()
        } else {
            format!("Show all hotkeys ({count})")
        };
        let button = settings_button(
            p,
            "hotkeys-show-all",
            label,
            None,
            ButtonVariant::Outline,
            false,
            None,
            move |page: &mut Self, _window, cx| {
                page.recorder.stop();
                page.store.update(cx, |store, cx| {
                    if !all {
                        // The full page starts at its top, not where the button was.
                        store.tracker(TAB).borrow_mut().pending_scroll =
                            Some(FULL_LIST_ANCHOR.to_string());
                    }
                    store.toggle_advanced_fold(TAB, cx);
                });
            },
            cx,
        );
        h_flex().w_full().child(button).into_any_element()
    }
}
