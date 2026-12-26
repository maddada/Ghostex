//! The Broadcasting pill's menu: turn Broadcast mode off this time, or turn it off and stop it
//! turning on by itself.
//!
//! CDXC:ScreenshotMode 2026-12-19 DECISION: User: "when i click on broadcast button in titlebar of the app we should show menu with 2 options, disable auto enabling and disable once (better names and once is above disable auto enabling". It opens however Broadcast mode was turned on, so the pill always answers a click the same way; with Turn on Broadcast mode automatically off there is only one thing left to do, so the click turns it off with no menu.

use gpui_component::menu::PopupMenu;

use super::popup_menu_builders::titlebar_popup_menu_with_scroll_behavior;
use crate::app::actions::TurnOffGpuiBroadcastMode;
use crate::app::consts::*;
use crate::app::helpers::titlebar::popup_rows::*;
use crate::app::helpers::titlebar::tooltips_and_popup_geometry::*;

/// The menu's rows, top to bottom: icon, label, and whether it also stops the automatic turning on.
const ROWS: [(&str, &str, bool); 2] = [
    ("titlebar/player-pause.svg", "Turn off for now", false),
    (
        "titlebar/ban.svg",
        "Turn off and stop turning on automatically",
        true,
    ),
];

pub(crate) fn titlebar_broadcast_popup_content_height() -> f32 {
    titlebar_popup_menu_height_for_rows(&[TITLEBAR_POPUP_MENU_ROW_HEIGHT; ROWS.len()])
}

pub(crate) fn build_gpui_titlebar_broadcast_popup_menu(
    menu: PopupMenu,
    width: f32,
    max_height: f32,
    scrollable: bool,
) -> PopupMenu {
    let mut menu = titlebar_popup_menu_with_scroll_behavior(menu, width, max_height, scrollable);
    for (icon, label, stop_automatic) in ROWS {
        menu = menu.menu_element(
            Box::new(TurnOffGpuiBroadcastMode { stop_automatic }),
            move |_, _| {
                titlebar_popup_standard_menu_row(
                    icon,
                    TITLEBAR_POPUP_MENU_ROW_ICON_SIZE,
                    ghostex_i18n::tr(label).to_string(),
                    false,
                )
            },
        );
    }
    menu
}
