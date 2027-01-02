//! Settings > Updates > Release notes on GitHub: where every Ghostex version says what changed.
//!
//! CDXC:Updates 2026-12-04 DECISION:
//! User (Q383 "Yes"), after asking the phone's Updates page to "link to the github of ghostex
//! (releases page) so i can see the changelog there": the computer's Settings > Updates gets the
//! same Release notes on GitHub row, opening the releases page; Go back keeps its Older versions row.
//! SEE-ALSO: apps/mobile/app/src/screens/settings/UpdatesPage.tsx (the phone's row).
use super::super::super::fields::{
    ButtonSize, ButtonVariant, explained, settings_button_sized, settings_list_item,
    settings_section,
};
use super::super::super::palette::SettingsPalette;
use super::UpdatesTab;
use super::this_version::RELEASES_URL;
use gpui::{AnyElement, Context, IntoElement, ParentElement as _};

impl UpdatesTab {
    pub(super) fn release_notes_section(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let row = settings_list_item(
            p,
            None,
            None,
            explained(
                p,
                "updates-release-notes",
                "Release notes on GitHub",
                "What changed in each version of Ghostex.",
            ),
            None,
            Some(settings_button_sized(
                p,
                "updates-release-notes",
                "Open GitHub",
                None,
                ButtonVariant::Default,
                ButtonSize::Sm,
                false,
                None,
                |_: &mut Self, _, cx| cx.open_url(RELEASES_URL),
                cx,
            )),
        );
        settings_section(p, "", None, None, vec![row]).map(IntoElement::into_any_element)
    }
}
