//! The page window's ⋯ menu panel and the two panels beside it, Snooze's lengths and More
//! (`more_menu.rs`): raised glass with 32px rows, a 6px inset, 12px corners, 16px icons and a
//! chevron on a row that opens a panel, in the colours the caller passes in. It depends on nothing
//! of the window, so the native modal preview draws this same panel
//! (`bin/native_modal_demo/page_window_menu.rs`).
//!
//! CDXC:SessionChat 2026-12-24 DECISION:
//! User, of this menu's twelve rows under four headings: "please lets simplify this now", then picked "B. Like the Inbox menu" on the page "A shorter Live page menu" (Q2759, Q2760): the Inbox menus' headings (gx-chat-core `extras/inbox_menu.rs`), "Off my list" (Snooze, Dismiss) and "Use elsewhere" (Copy reference, Share link, Open in browser), then More, which opens Star page, Export page, Import answers and one Light theme switch in place of the Dark and Light rows. Reference in chat and the title and age on top are gone, and Ask for changes shows only while the page's bar has no button for it. Supersedes the 2026-11-25 picks D (sections "This page" and "Share") and G (the title header).
//!
//! CDXC:SessionChat 2026-11-25 DECISION:
//! User, of the Live page window's ⋯ menu ("color of the bg of that menu and it's style in general is bit too basic"), picked from the mockup page (page-window/page.html, Q4904): "A (but bit darker bg in darkmode pls) + D + G". A: raised glass, a thinner grey glass over a stronger blur with a 14% hairline, a lit 1px top edge, 12px corners and a soft shadow (the host window's own, `more_menu.rs`), a 10% hover wash with 8px corners, and in dark mode a fill a step darker than A's.

use crate::app::helpers::menu_letters::{menu_key_cell, menu_row_key};
use crate::app::window::native_modal_kit::{SwitchOff, SwitchShape, draw_switch};
use ghostex_gx_core::menu_letters::{MenuLabel, MenuLetter, menu_letters};
use ghostex_gx_protocol::snooze::{CUSTOM_LABEL, SNOOZE_CHOICES};
use gpui::{
    AnyElement, App, BoxShadow, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, div, point, px, svg,
};
use std::rc::Rc;

/// The menu's width and inset; the narrower widths of the Snooze lengths and of More.
pub(crate) const MENU_WIDTH: f32 = 232.0;
pub(crate) const SUBMENU_WIDTH: f32 = 150.0;
pub(crate) const MORE_WIDTH: f32 = 190.0;
const MENU_PADDING: f32 = 6.0;
/// The panels' corners, which their host windows take too (`frosted_host.rs`
/// `PAGE_WINDOW_MENU_HOST_RADIUS`).
pub(crate) const MENU_RADIUS: f32 = crate::app::window::native_modal_kit::UI_RADIUS_PANEL;
pub(crate) const ROW_HEIGHT: f32 = 32.0;
const HEADING_HEIGHT: f32 = 24.0;
const SEPARATOR_HEIGHT: f32 = 9.0;
const ROW_PADDING_X: f32 = 10.0;

/// What a row of the menu, or of its More panel, does.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MoreAction {
    Snooze,
    Dismiss,
    AskForChanges,
    SkipAll,
    CopyReference,
    ShareLink,
    OpenInBrowser,
    More,
    Star,
    Export,
    Import,
    LightTheme,
}

/// One row: its label, its icon, and what it shows at its right: a chevron when it opens a panel, a
/// switch when it turns something on and off.
#[derive(Clone, Copy)]
pub(crate) struct MenuRow {
    pub(crate) label: &'static str,
    pub(crate) icon: Option<&'static str>,
    pub(crate) submenu: bool,
    pub(crate) switch: Option<bool>,
    /// What a press does; `None` on the Snooze lengths, which go by their place.
    pub(crate) action: Option<MoreAction>,
}

/// What a panel shows, top to bottom: section headings, lines, and the rows a press picks.
#[derive(Clone)]
pub(crate) enum MenuLine {
    Heading(&'static str),
    Separator,
    Row(MenuRow),
}

impl MenuLine {
    fn height(&self) -> f32 {
        match self {
            MenuLine::Heading(_) => HEADING_HEIGHT,
            MenuLine::Separator => SEPARATOR_HEIGHT,
            MenuLine::Row(_) => ROW_HEIGHT,
        }
    }
}

/// Which rows the page has now.
#[derive(Clone, Copy, Default)]
pub(crate) struct MenuOffers {
    /// The page still waits for answers.
    pub(crate) snooze: bool,
    /// The page is still on a list.
    pub(crate) dismiss: bool,
    /// The page's bar has no button for these (send_bar.rs).
    pub(crate) ask_for_changes: bool,
    pub(crate) skip_all: bool,
    pub(crate) copy_reference: bool,
    /// Whether the page is starred; `None` while its session is not known.
    pub(crate) starred: Option<bool>,
    /// Whether the page is light; `None` while its theme can't be switched.
    pub(crate) light: Option<bool>,
}

fn row(action: MoreAction, label: &'static str, icon: &'static str) -> MenuLine {
    MenuLine::Row(MenuRow {
        label,
        icon: Some(icon),
        submenu: matches!(action, MoreAction::Snooze | MoreAction::More),
        switch: None,
        action: Some(action),
    })
}

/// The menu's lines.
pub(crate) fn menu_lines(offers: MenuOffers) -> Vec<MenuLine> {
    let mut lines = Vec::with_capacity(12);
    if offers.snooze || offers.dismiss {
        lines.push(MenuLine::Heading("Off my list"));
    }
    // Snooze first, always (User: "put snooze as top option here").
    if offers.snooze {
        lines.push(row(
            MoreAction::Snooze,
            "Snooze",
            "modals/settings/moon.svg",
        ));
    }
    if offers.dismiss {
        lines.push(row(MoreAction::Dismiss, "Dismiss", "titlebar/x.svg"));
    }
    if offers.ask_for_changes || offers.skip_all {
        lines.push(MenuLine::Heading("Tell the agent"));
    }
    if offers.ask_for_changes {
        lines.push(row(
            MoreAction::AskForChanges,
            "Ask for changes\u{2026}",
            "titlebar/edit.svg",
        ));
    }
    if offers.skip_all {
        lines.push(row(
            MoreAction::SkipAll,
            "Skip all",
            "titlebar/arrow-right.svg",
        ));
    }
    lines.push(MenuLine::Heading("Use elsewhere"));
    if offers.copy_reference {
        lines.push(row(
            MoreAction::CopyReference,
            "Copy reference",
            "titlebar/hash.svg",
        ));
    }
    lines.extend([
        row(
            MoreAction::ShareLink,
            "Share link\u{2026}",
            "titlebar/link.svg",
        ),
        row(
            MoreAction::OpenInBrowser,
            "Open in browser",
            "titlebar/external-link.svg",
        ),
        MenuLine::Separator,
        row(MoreAction::More, "More", "titlebar/dots.svg"),
    ]);
    lines
}

/// The lines of the panel More opens.
///
/// CDXC:SessionChat 2026-11-16 DECISION: the user picked the ⋯ menu for the page window's star (Q3545 on the star-resources page); the rest is on gx-chat-core questions/later.rs `starred_page_ids`.
pub(crate) fn more_lines(offers: MenuOffers) -> Vec<MenuLine> {
    let mut lines = Vec::with_capacity(4);
    match offers.starred {
        Some(true) => lines.push(row(
            MoreAction::Star,
            "Unstar page",
            "titlebar/star-filled.svg",
        )),
        Some(false) => lines.push(row(MoreAction::Star, "Star page", "titlebar/star.svg")),
        None => {}
    }
    lines.extend([
        row(MoreAction::Export, "Export page", "titlebar/file-down.svg"),
        row(MoreAction::Import, "Import answers", "titlebar/file-up.svg"),
    ]);
    // The page's theme is switched here, not on the page (CDXC:SessionChat 2026-12-06 DECISION in
    // server/src/visual_pages/kit.rs).
    if let Some(light) = offers.light {
        lines.push(MenuLine::Row(MenuRow {
            label: "Light theme",
            icon: Some("modals/settings/sun.svg"),
            submenu: false,
            switch: Some(light),
            action: Some(MoreAction::LightTheme),
        }));
    }
    lines
}

/// What the rows of `lines` do, in order.
pub(crate) fn row_actions(lines: &[MenuLine]) -> Vec<Option<MoreAction>> {
    lines
        .iter()
        .filter_map(|line| match line {
            MenuLine::Row(row) => Some(row.action),
            _ => None,
        })
        .collect()
}

/// Snooze's lengths, a line and Custom…, the app's one list (gx-protocol snooze.rs).
pub(crate) fn snooze_lines() -> Vec<MenuLine> {
    let row = |label| {
        MenuLine::Row(MenuRow {
            label,
            icon: None,
            submenu: false,
            switch: None,
            action: None,
        })
    };
    SNOOZE_CHOICES
        .iter()
        .map(|choice| row(choice.label))
        .chain([MenuLine::Separator, row(CUSTOM_LABEL)])
        .collect()
}

/// The menu's colours.
#[derive(Clone, Copy)]
pub(crate) struct MenuInk {
    pub(crate) light: bool,
    pub(crate) foreground: gpui::Hsla,
    pub(crate) muted: gpui::Hsla,
    pub(crate) icon: gpui::Hsla,
    pub(crate) hover: gpui::Hsla,
    pub(crate) border: gpui::Hsla,
    /// The lines between sections.
    pub(crate) line: gpui::Hsla,
    /// The lit 1px edge along the panel's top.
    pub(crate) top_edge: gpui::Hsla,
    pub(crate) fill: gpui::Hsla,
}

/// A panel's height for `lines`, its border included.
pub(crate) fn height(lines: &[MenuLine]) -> f32 {
    lines.iter().map(MenuLine::height).sum::<f32>() + 2.0 * MENU_PADDING + 2.0
}

/// How far below the panel's top its row number `index` is, its border and inset included: a panel
/// opened beside a row lines its own first row up with it.
pub(crate) fn row_top(lines: &[MenuLine], index: usize) -> f32 {
    let line = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| matches!(line, MenuLine::Row(_)))
        .nth(index)
        .map_or(0, |(line, _)| line);
    1.0 + MENU_PADDING + lines[..line].iter().map(MenuLine::height).sum::<f32>()
}

/// The letter each row is picked with (gx-core menu_letters.rs), counting rows only.
pub(crate) fn row_letters(lines: &[MenuLine]) -> Vec<Option<MenuLetter>> {
    let labels: Vec<_> = lines
        .iter()
        .filter_map(|line| match line {
            MenuLine::Row(row) => Some(Some(MenuLabel::english(row.label))),
            _ => None,
        })
        .collect();
    menu_letters(&labels)
}

/// A panel of `lines`, filling what holds it; `pick` gets the index of the row pressed (counting
/// rows only), `open` marks the submenu row whose submenu is open.
pub(crate) fn panel(
    id: &'static str,
    ink: MenuInk,
    lines: Vec<MenuLine>,
    open: Option<usize>,
    pick: Rc<dyn Fn(usize, &mut App)>,
) -> AnyElement {
    let hover = ink.hover;
    let letters = row_letters(&lines);
    let mut rows = 0;
    // A menu with an arrow keeps its column in every row, so its letters line up.
    let arrows = lines
        .iter()
        .any(|line| matches!(line, MenuLine::Row(row) if row.submenu));
    frame(id, ink)
        .role(gpui::Role::Menu)
        .aria_label("Page actions")
        .children(lines.into_iter().map(|line| {
            match line {
                MenuLine::Heading(label) => div()
                    .flex_shrink_0()
                    .h(px(HEADING_HEIGHT))
                    .px(px(ROW_PADDING_X))
                    .pb(px(4.0))
                    .flex()
                    .items_end()
                    .text_size(px(11.0))
                    .line_height(px(13.0))
                    .text_color(ink.foreground.opacity(0.58))
                    .child(label)
                    .into_any_element(),
                MenuLine::Separator => div()
                    .flex_shrink_0()
                    .h(px(SEPARATOR_HEIGHT))
                    .px(px(ROW_PADDING_X))
                    .flex()
                    .items_center()
                    .child(div().flex_1().h(px(1.0)).bg(ink.line))
                    .into_any_element(),
                MenuLine::Row(row) => {
                    let index = rows;
                    rows += 1;
                    let pick = pick.clone();
                    let mut item = div()
                        .id(gpui::SharedString::from(format!("{id}:{index}")))
                        .role(gpui::Role::MenuItem)
                        .aria_label(row.label)
                        .w_full()
                        .h(px(ROW_HEIGHT))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .px(px(ROW_PADDING_X))
                        .gap(px(8.0))
                        .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL))
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover));
                    if open == Some(index) {
                        item = item.bg(hover);
                    }
                    if let Some(icon) = row.icon {
                        item = item.child(
                            svg()
                                .path(icon)
                                .size(px(16.0))
                                .flex_shrink_0()
                                .text_color(ink.icon),
                        );
                    }
                    item = item.child(div().flex_1().min_w_0().truncate().child(row.label));
                    if let Some(key) = menu_row_key(letters[index], None) {
                        item = item.child(menu_key_cell(key, ink.foreground.into(), 1.0));
                    }
                    if let Some(on) = row.switch {
                        item = item
                            .role(gpui::Role::MenuItemCheckBox)
                            .aria_toggled(if on {
                                gpui::Toggled::True
                            } else {
                                gpui::Toggled::False
                            })
                            .child(draw_switch(
                                SwitchShape::SMALL,
                                SwitchOff {
                                    track: ink.foreground.opacity(0.18).into(),
                                    edge: None,
                                    thumb: ink.foreground.opacity(0.75).into(),
                                },
                                ink.light,
                                on,
                                false,
                            ));
                    } else if arrows && !row.submenu {
                        item = item.child(div().flex_none().w(px(14.0)));
                    }
                    if row.submenu {
                        item = item.child(
                            svg()
                                .path("titlebar/chevron-right.svg")
                                .size(px(14.0))
                                .flex_shrink_0()
                                .text_color(ink.muted),
                        );
                    }
                    item.on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        pick(index, cx);
                    })
                    .into_any_element()
                }
            }
        }))
        .into_any_element()
}

/// A panel's glass: its inset, corners, edges and type.
pub(crate) fn frame(id: &'static str, ink: MenuInk) -> Stateful<Div> {
    div()
        .id(id)
        .font_family(crate::ui_fonts::UI_FONT)
        .size_full()
        .flex()
        .flex_col()
        .p(px(MENU_PADDING))
        .rounded(px(MENU_RADIUS))
        .border_1()
        .border_color(ink.border)
        .bg(ink.fill)
        .shadow(vec![BoxShadow {
            color: ink.top_edge,
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(0.0),
            spread_radius: px(0.0),
            inset: true,
        }])
        .text_color(ink.foreground)
        .font_weight(gpui::FontWeight::NORMAL)
        .text_size(px(13.0))
        .line_height(px(16.0))
}
