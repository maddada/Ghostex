//! The page window's ⋯ menu panel and the two panels beside it, Snooze's lengths and More
//! (`more_menu.rs`): raised glass with 32px rows, a 6px inset, 12px corners, 16px icons and a
//! chevron on a row that opens a panel, in the colours the caller passes in. It depends on nothing
//! of the window, so the native modal preview draws this same panel
//! (`bin/native_modal_demo/page_window_menu.rs`).
//!
//! CDXC:SessionChat 2026-12-24 DECISION:
//! User, of this menu's twelve rows under four headings: "please lets simplify this now", then picked "B. Like the Inbox menu" on the page "A shorter Live page menu" (Q2759, Q2760): the Inbox menus' headings (gx-chat-core `extras/inbox_menu.rs`), "Off my list" (Snooze, Dismiss) and "Use elsewhere" (Copy reference, Share link, Open in browser), then More, which opens Star page and one row for the page's theme (with Export page and Import answers until they moved into the Share window on 2027-01-01) in place of the Dark and Light rows. Reference in chat and the title and age on top are gone, and Ask for changes shows only while the page's bar has no button for it. Supersedes the 2026-11-25 picks D (sections "This page" and "Share") and G (the title header).
//!
//! CDXC:SessionChat 2026-12-25 DECISION:
//! User, of the Light theme row that was a switch here for a day: "make the light theme button not show toggle. should be a button that toggles the theme instead". So it is a plain row named by what a press does, "Light theme" (sun) while the page is dark and "Dark theme" (moon) while it is light; the page changes at once and the menu closes, as after any other row. The Files view's page menu (native_docs/page_theme_menu.rs) and the phone (`CardMoreMenu.tsx` `pageThemeRow`) have the same row.
//!
//! CDXC:SessionChat 2026-11-25 DECISION:
//! User, of the Live page window's ⋯ menu ("color of the bg of that menu and it's style in general is bit too basic"), picked from the mockup page (page-window/page.html, Q4904): "A (but bit darker bg in darkmode pls) + D + G". A: raised glass, a thinner grey glass over a stronger blur with a 14% hairline, a lit 1px top edge, 12px corners and a soft shadow (the host window's own, `more_menu.rs`), a 10% hover wash with 8px corners, and in dark mode a fill a step darker than A's.

use crate::app::helpers::menu_letters::{hotkey_waits_for_pointer, menu_key_cell, menu_row_key};
use ghostex_gx_chat_core::extras::page_menu::{self, PageAction, PageLine, PageOffers};
use ghostex_gx_core::menu_letters::{MenuLabel, MenuLetter, menu_letters};
use ghostex_gx_protocol::snooze::{CUSTOM_LABEL, SNOOZE_CHOICES};
use gpui::{
    AnyElement, AnyView, App, BoxShadow, Div, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Window, div, point, px, svg,
};
use std::rc::Rc;

pub(crate) const MENU_TEXT: f32 = 13.0;
/// The menu's width and inset; the narrower widths of the Snooze lengths and of More.
pub(crate) const MENU_WIDTH: f32 = 232.0;
pub(crate) const SUBMENU_WIDTH: f32 = 150.0;
/// 24 of it is the room a hidden hotkey may take (`HIDDEN_HOTKEY_ROOM`), for Find in page's.
pub(crate) const MORE_WIDTH: f32 = 214.0;
const MENU_PADDING: f32 = 6.0;
/// The panels' corners, which their host windows take too (`frosted_host.rs`
/// `PAGE_WINDOW_MENU_HOST_RADIUS`).
pub(crate) const MENU_RADIUS: f32 = crate::app::window::native_modal_kit::UI_RADIUS_PANEL;
pub(crate) const ROW_HEIGHT: f32 = 32.0;
const HEADING_HEIGHT: f32 = 24.0;
const SEPARATOR_HEIGHT: f32 = 9.0;
const ROW_PADDING_X: f32 = 10.0;
/// What a row of a menu with arrows has besides its label: border and inset, its padding, icon,
/// letter and arrow, the gaps between them, and some air, so a name that just fits is not cut.
const BESIDE_LABEL: f32 =
    2.0 + 2.0 * (MENU_PADDING + ROW_PADDING_X) + 16.0 + 18.0 + 14.0 + 24.0 + 6.0;
/// The most the menu widens for the sender's name.
const MENU_WIDTH_MOST: f32 = 320.0;

/// The menu's width with a label `label` wide in it.
pub(crate) fn menu_width(label: f32) -> f32 {
    (label.ceil() + BESIDE_LABEL).clamp(MENU_WIDTH, MENU_WIDTH_MOST)
}

/// What a row says on hover.
pub(crate) type RowTip = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;

/// One row: its label, its icon, and whether it opens a panel (a chevron at its right).
#[derive(Clone)]
pub(crate) struct MenuRow {
    pub(crate) label: SharedString,
    pub(crate) icon: Option<&'static str>,
    /// The icon's own colour (an agent's logo); the menu's otherwise.
    pub(crate) icon_color: Option<Hsla>,
    pub(crate) tip: Option<RowTip>,
    pub(crate) submenu: bool,
    /// What a press does; `None` on the Snooze lengths, which go by their place.
    pub(crate) action: Option<PageAction>,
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

fn row(action: PageAction) -> MenuLine {
    MenuLine::Row(MenuRow {
        label: action.label().into(),
        icon: Some(action.icon()),
        icon_color: None,
        tip: None,
        submenu: matches!(action, PageAction::Snooze | PageAction::More),
        action: Some(action),
    })
}

/// The menu's lines, from the list every row of this page has too (gx-chat-core
/// `extras/page_menu.rs`).
pub(crate) fn menu_lines(offers: &PageOffers) -> Vec<MenuLine> {
    page_menu::lines(offers)
        .into_iter()
        .map(|line| match line {
            PageLine::Heading(label) => MenuLine::Heading(label),
            PageLine::Separator => MenuLine::Separator,
            PageLine::Row(action) => row(action),
        })
        .collect()
}

/// The lines of the panel More opens.
pub(crate) fn more_lines(offers: &PageOffers) -> Vec<MenuLine> {
    // Export page is the browser's: here it is in the Share window.
    (page_menu::more(offers).into_iter())
        .filter(|action| *action != PageAction::Export)
        .map(row)
        .collect()
}

/// The label and icon of the row that switches a page's theme, named by what a press does.
pub(crate) fn page_theme_row(light: bool) -> (&'static str, &'static str) {
    let action = page_menu::theme_action(light);
    (action.label(), action.icon())
}

/// What the rows of `lines` do, in order.
pub(crate) fn row_actions(lines: &[MenuLine]) -> Vec<Option<PageAction>> {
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
    let row = |label: &'static str| {
        MenuLine::Row(MenuRow {
            label: label.into(),
            icon: None,
            icon_color: None,
            tip: None,
            submenu: false,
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
    // The sender's label holds a name, which the shared list of letters can't know.
    let sender = |row: &MenuRow| row.action == Some(PageAction::OpenSender);
    let rows = lines.iter().filter_map(|line| match line {
        MenuLine::Row(row) => Some(row),
        _ => None,
    });
    let labels: Vec<_> = (rows.clone())
        .map(|row| (!sender(row)).then(|| MenuLabel::english(&row.label)))
        .collect();
    menu_letters(&labels)
        .into_iter()
        .zip(rows)
        .map(|(letter, row)| match sender(row) {
            true => Some(MenuLetter { letter: 'g' }),
            false => letter,
        })
        .collect()
}

/// A panel of `lines`, filling what holds it; `pick` gets the index of the row pressed (counting
/// rows only) and whether Option or Alt was held, `open` marks the submenu row whose submenu is
/// open. `find_key` is the hotkey of Find in page.
pub(crate) fn panel(
    id: &'static str,
    ink: MenuInk,
    lines: Vec<MenuLine>,
    open: Option<usize>,
    find_key: Option<String>,
    pick: Rc<dyn Fn(usize, bool, &mut App)>,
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
                        .aria_label(row.label.clone())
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
                                .text_color(row.icon_color.unwrap_or(ink.icon)),
                        );
                    }
                    item = item.child(div().flex_1().min_w_0().truncate().child(row.label));
                    let hotkey =
                        (find_key.as_deref()).filter(|_| row.action == Some(PageAction::Find));
                    if let Some(key) = menu_row_key(letters[index], hotkey) {
                        let cell = menu_key_cell(key, ink.foreground.into(), 1.0);
                        item = if hotkey_waits_for_pointer(hotkey) {
                            let lit = SharedString::from(format!("{id}:{index}"));
                            item.group(lit.clone())
                                .child(cell.invisible().group_hover(lit, |cell| cell.visible()))
                        } else {
                            item.child(cell)
                        };
                    }
                    if arrows && !row.submenu {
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
                    if let Some(tip) = row.tip {
                        item = item.tooltip(move |window, cx| tip(window, cx));
                    }
                    item.on_click(move |event, _, cx| {
                        cx.stop_propagation();
                        pick(index, event.modifiers().alt, cx);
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
        .text_size(px(MENU_TEXT))
        .line_height(px(16.0))
}
