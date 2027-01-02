//! The rows this view draws on Settings > Terminal: the Monospace font and its size in front, and in
//! Power User Flags the colours, how the text is drawn, and where the Commands pane docks.
//! The Terminal page (tabs/general/terminal.rs) holds a [`ThemeTab`] made for it and asks for them,
//! so each row has one drawing whatever page it is on (CDXC:Settings 2026-12-27 in the settings
//! catalog's general/terminal.rs).
use super::super::super::fields::{open_picker, settings_section_standing};
use super::super::super::model::SettingsTabId;
use super::super::super::page::PageBlock;
use super::super::super::palette::SettingsPalette;
use super::super::super::search::GeneralSearch;
use super::super::super::store::{SettingsStore, SettingsValues};
use super::{ThemeCx, ThemeTab};
use gpui::{AnyElement, App, AppContext as _, Context, Entity, SharedString, Window};
use std::rc::Rc;

/// The rows, by where the Terminal page puts them.
pub(crate) struct TerminalPageRows {
    pub(crate) font: Option<AnyElement>,
    pub(crate) font_size: Option<AnyElement>,
    /// The whole Colors section.
    pub(crate) colours: Option<PageBlock>,
    pub(crate) text: Vec<AnyElement>,
    pub(crate) commands_pane: Vec<AnyElement>,
}

/// The catalog section of Settings > Terminal that lists `key`.
fn section_of(key: &str) -> &'static str {
    use ghostex_settings_catalog::terminal_look::TERMINAL_THEME_KEYS;
    match key {
        "terminalFontFamily" | "terminalFontSize" => "terminal",
        "commandsPanelSide" | "commandsPanelDefaultHeightPx" => "terminalCommandsPane",
        key if TERMINAL_THEME_KEYS.contains(&key) => "terminalColours",
        _ => "terminalText",
    }
}

/// The view Terminal and General ask for the rows drawn here.
pub(crate) fn look_rows_view(
    store: &Entity<SettingsStore>,
    page: SettingsTabId,
    window: &mut Window,
    cx: &mut App,
) -> Entity<ThemeTab> {
    cx.new(|cx| ThemeTab::new(store.clone(), page, window, cx))
}

impl ThemeTab {
    /// The rows `search` shows in this pass (the page body or its fold).
    pub(crate) fn terminal_page_rows(
        &mut self,
        p: SettingsPalette,
        values: SettingsValues,
        search: &GeneralSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> TerminalPageRows {
        let searching = search.is_searching();
        let flags_pass = search.is_fold_pass();
        let search = search.clone();
        let t = ThemeCx {
            p,
            values,
            searching,
            visible: Rc::new(move |key: &str| {
                let section = section_of(key);
                if search.setting_visible(section, key) {
                    return true;
                }
                // A hit on a light-mode twin row shows the row the page draws for it.
                let twin = ghostex_settings_catalog::setups::setup_key(key, true);
                searching && twin != key && search.setting_visible(section, twin)
            }),
            flags_pass,
            plain_rows: true,
            shown_above_fold: Vec::new(),
            glass_blocked: false,
            native_picker: true,
        };
        let font = self.monospace_font_row(&t, window, cx);
        let font_size = self.terminal_font_size_row(&t, window, cx);
        let colour_rows = self.terminal_colour_rows(&t, window, cx);
        let (about, preview, flip) = self.terminal_colours_heading(&p, cx);
        let colours = settings_section_standing(&p, "Colors", about, preview, flip, colour_rows)
            .map(|section| PageBlock::section("terminalColours", section));
        TerminalPageRows {
            font,
            font_size,
            colours,
            text: self.terminal_text_rows(&t, window, cx),
            commands_pane: self.commands_pane_look_rows(&t, window, cx),
        }
    }

    /// In Auto, which setup's colours these are and the button to the other one: the palette and the
    /// background are kept apart for dark and light, as on Themes (`setup_heading`).
    fn terminal_colours_heading(
        &self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> (
        Option<SharedString>,
        Option<SharedString>,
        Option<AnyElement>,
    ) {
        let store = self.store.read(cx);
        if !store.appearance_is_auto() {
            return (None, None, None);
        }
        let light = store.setup_light();
        let previewing = light != crate::app::helpers::real_system_uses_light_appearance();
        let about = match (light, previewing) {
            (false, false) => "The colors of your dark look.",
            (true, false) => "The colors of your light look.",
            (false, true) => {
                "Showing your dark look while you change it. Ghostex goes back when you flip back or leave this page."
            }
            (true, true) => {
                "Showing your light look while you change it. Ghostex goes back when you flip back or leave this page."
            }
        };
        let flip = self.setup_flip_button(p, "terminal-setup-flip", cx);
        let preview = previewing.then(|| "Preview".into());
        (Some(about.into()), preview, Some(flip))
    }

    /// The Pick Color dialog of the terminal's background, once its row has drawn.
    pub(crate) fn open_terminal_background_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        open_picker(self, "workspaceBackgroundColor", "#121212", window, cx);
    }
}
