//! The last section of Settings > Extensions' Staff picks and Built-in tabs: the Settings pages the
//! list on the left leaves out because what they are about isn't set up yet (page_listing.rs,
//! CDXC:Settings 2026-12-27 DECISION there), each with Open. A page of an extension that is off has
//! that extension's card on this page instead.
use super::super::super::fields::{
    ButtonSize, ButtonVariant, explained, settings_button_sized, settings_icon, settings_list_item,
    settings_section,
};
use super::super::super::palette::SettingsPalette;
use super::ExtensionsTab;
use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _, SharedString};

const TITLE: &str = "More settings";
const DESCRIPTION: &str = "Things you haven't turned on or set up yet. Once you do, their page joins the list on the left. Search finds them too.";

impl ExtensionsTab {
    pub(super) fn render_more_pages_section(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pages = self.store.read(cx).pages_not_in_use();
        let rows = pages
            .into_iter()
            .map(|tab| {
                let intro = ghostex_settings_catalog::page_intro(tab.id()).unwrap_or_default();
                let open = settings_button_sized(
                    p,
                    SharedString::from(format!("extensions-more-page-{}", tab.id())),
                    "Open",
                    None,
                    ButtonVariant::Outline,
                    ButtonSize::Sm,
                    false,
                    None,
                    move |page: &mut Self, _window, cx| {
                        page.store
                            .update(cx, |store, cx| store.set_active_tab(tab, cx));
                    },
                    cx,
                );
                settings_list_item(
                    p,
                    None,
                    Some(settings_icon(tab.icon(), 18.0, p.muted).into_any_element()),
                    explained(
                        p,
                        format!("extensions-more-page-{}", tab.id()),
                        tab.title(),
                        intro,
                    ),
                    None,
                    Some(open),
                )
            })
            .collect();
        settings_section(p, TITLE, Some(DESCRIPTION.into()), None, rows)
            .map(|section| section.into_any_element())
    }
}
