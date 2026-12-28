//! The rows this view draws on Settings > General: Text and size (the App font, Scale and More size
//! options), and in the page's Power User Flags how the chat's text reads, the sidebar's width, the
//! window's frame, the active pane's outline, the panels and how long pop-ups stay. The General page
//! (tabs/general/first_page.rs) holds a [`ThemeTab`] made for it and asks for them, as Settings >
//! Terminal does (terminal_page.rs) (CDXC:Settings 2026-12-28 in the settings catalog's layout.rs).
use super::super::super::fields::settings_section;
use super::super::super::page::PageBlock;
use super::super::super::palette::SettingsPalette;
use super::super::super::search::GeneralSearch;
use super::super::super::store::SettingsValues;
use super::{ThemeCx, ThemeTab};
use gpui::{Context, Window};
use std::rc::Rc;

/// The catalog sections of these rows, all on General (`GENERAL_GROUPS`).
const SECTIONS: [&str; 3] = ["textFonts", "sizeZoom", "windowLayout"];

/// The blocks, by where the General page puts them.
pub(crate) struct GeneralPageBlocks {
    pub(crate) text_size: Option<PageBlock>,
    /// The groups of the Power User Flags fold, which a search shows on the page.
    pub(crate) rare: Vec<PageBlock>,
}

impl ThemeTab {
    /// The blocks `search` shows in this pass (the page body or its fold).
    pub(crate) fn general_page_blocks(
        &mut self,
        p: SettingsPalette,
        values: SettingsValues,
        search: &GeneralSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> GeneralPageBlocks {
        let searching = search.is_searching();
        let flags_pass = search.is_fold_pass();
        let search = search.clone();
        let shows = move |key: &str| {
            SECTIONS
                .iter()
                .any(|section| search.setting_visible(section, key))
        };
        let t = ThemeCx {
            p,
            values,
            searching,
            visible: Rc::new(move |key: &str| {
                // A hit on a light-mode twin row shows the row the page draws for it.
                let twin = ghostex_settings_catalog::setups::setup_key(key, true);
                shows(key) || (searching && twin != key && shows(twin))
            }),
            flags_pass,
            plain_rows: true,
            shown_above_fold: Vec::new(),
            glass_blocked: false,
            native_picker: true,
        };
        let mut text_size = self.app_font_rows(&t, window, cx);
        text_size.extend(self.interface_scale_rows(&t, window, cx));
        let text_size = settings_section(&p, "Text and size", None, None, text_size)
            .map(|section| PageBlock::section("textSize", section));
        let rare = [
            ("text", self.chat_text_section(&t, window, cx)),
            ("panelSizes", self.panel_sizes_section(&t, window, cx)),
            ("windowFrame", self.window_frame_section(&t, cx)),
            ("panes", self.panes_section(&t, window, cx)),
            ("panels", self.panels_section(&t, window, cx)),
            ("popUps", self.pop_ups_section(&t, window, cx)),
        ]
        .into_iter()
        .filter_map(|(anchor, section)| Some(PageBlock::section(anchor, section?)))
        .collect();
        GeneralPageBlocks { text_size, rare }
    }
}
