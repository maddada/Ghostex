//! The extension card grid (extensions-modal/extension-card.tsx (deleted 2026-10-01), extension-surface.tsx (deleted 2026-10-01) and
//! extension-grid.css): `ExtensionGridCard`, the three-to-a-row `ExtensionCardGrid` whose wide
//! cells (an inline editor) land under the row holding their card, the labelled
//! `ExtensionCardGroup`, the icon tiles, the empty states and the dashed Add view cell.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::RowControl;
use super::super::super::fields::{
    InfoIcon, SizedButtonSize, SizedButtonVariant, icon, settings_icon, settings_sized_button,
    tooltip_text,
};
use super::super::super::palette::SettingsPalette;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ClickEvent, Context, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px, svg,
};
use gpui_component::{h_flex, v_flex};
use std::rc::Rc;
use std::sync::Arc;

/// `.extension-card-grid { gap: 0.625rem }`.
pub(crate) const GRID_GAP: f32 = 10.0;
/// A card's main row: its icon tile, the name line and one line of description, always this tall
/// (CDXC:Extensions 2026-11-11 "same height" in `grid_card`).
pub(crate) const CARD_ROW_HEIGHT: f32 = 40.0;
/// A card's sub-row (an option switch, Collab's status), always this tall, under a hairline.
pub(crate) const CARD_SUB_ROW_HEIGHT: f32 = 32.0;
/// A card without a sub-row: the main row, 10px above and below, and the 1px edge.
pub(crate) const CARD_MIN_HEIGHT: f32 = CARD_ROW_HEIGHT + 20.0 + 2.0;
/// `EXTENSION_ICON_COLOR` (`#b9b9b9`; the light theme's `--extension-icon-color` is `#525252`).
pub(crate) fn extension_icon_color(p: &SettingsPalette) -> gpui::Rgba {
    if p.light {
        gpui::rgb(0x525252)
    } else {
        gpui::rgb(0xb9b9b9)
    }
}

/// A Community extension's GitHub mark, in the card's icon grey: opens its folder in the
/// Ghostex-extensions repo (the catalog's `sourceUrl`) in the browser. A press on it never opens
/// the card's own page.
///
/// CDXC:Extensions 2026-11-14 DECISION:
/// User: "for all community extensions we have to have a small github logo on their card that takes you to their folder in the github repo for ghostex-extensions". Every card from the Community catalog (its Store card, its Installed card, its detail page) shows the real GitHub mark once, with "View source on GitHub"; built-in extensions and folder installs that aren't in the catalog have none.
/// SEE-ALSO: server/src/extensions/catalog.rs (`fill_source_urls`), the extensions repo's tooling/build-catalog.mjs.
pub(crate) fn github_source_button(
    p: &SettingsPalette,
    id: impl Into<SharedString>,
    url: String,
    size: f32,
) -> AnyElement {
    let hover = p.foreground_alpha(0.08);
    div()
        .id(id.into())
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .size(px(size + 8.0))
        .rounded(px(5.0))
        .cursor_pointer()
        .hover(move |this| this.bg(hsla(hover)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            cx.open_url(&url);
        })
        .tooltip(tooltip_text("View source on GitHub"))
        .child(settings_icon(
            "titlebar/github-mark.svg",
            size,
            extension_icon_color(p),
        ))
        .into_any_element()
}

/// The columns of `.extension-card-grid` for a grid `width` wide (its container queries): two
/// cards to a row, one in a narrow column. Settings > Updates' cards use it; the Extensions page
/// lists its cards one to a row ([`EXTENSION_LIST_COLUMNS`]).
pub(crate) fn grid_columns(width: f32) -> usize {
    if width <= 420.0 { 1 } else { 2 }
}

/// The Extensions page's cards (Built-in, Installed, Store, Sharing and the user's own views)
/// stand one to a row (CDXC:Extensions 2026-11-11 in `grid_card`).
pub(crate) const EXTENSION_LIST_COLUMNS: usize = 1;

/// The width of the page column: what a page beside its group's list fills, or less in a narrow
/// window (the Settings body's 16px padding and gap around the dual navigation rail, and the page's
/// 20px gutters). Known before the page is drawn: one that measures itself starts from it, or its
/// first picture is laid out for another width and the page jumps.
pub(crate) fn page_column_width(window: &Window) -> f32 {
    let viewport = f32::from(window.viewport_size().width);
    let area = viewport
        - 16.0 * 3.0
        - super::super::super::rail::RAIL_WIDTH
        - super::super::super::rail::icon_rail_extra(window);
    (area - super::super::super::page::CONTENT_GUTTER * 2.0)
        .min(super::super::super::page::CONTENT_MAX_WIDTH)
        .max(0.0)
}

/// One cell of the grid: a card and the wide editor that belongs under its row, if open.
pub(crate) struct GridCell {
    pub(crate) card: AnyElement,
    pub(crate) wide: Option<AnyElement>,
}

impl GridCell {
    pub(crate) fn card(card: AnyElement) -> Self {
        Self { card, wide: None }
    }
}

/// `ExtensionCardGrid`: rows of `columns` cards of equal width (and equal height within a row);
/// each wide cell follows the row its card is in, and `trailing_wide` goes after every row.
pub(crate) fn card_grid(
    cells: Vec<GridCell>,
    trailing_wide: Option<AnyElement>,
    columns: usize,
) -> AnyElement {
    let columns = columns.max(1);
    let mut rows: Vec<AnyElement> = Vec::new();
    let mut cells = cells.into_iter().peekable();
    while cells.peek().is_some() {
        let mut row_cards: Vec<AnyElement> = Vec::new();
        let mut row_wide: Vec<AnyElement> = Vec::new();
        for _ in 0..columns {
            let Some(cell) = cells.next() else {
                break;
            };
            row_cards.push(cell.card);
            if let Some(wide) = cell.wide {
                row_wide.push(wide);
            }
        }
        let filler = columns - row_cards.len();
        rows.push(
            h_flex()
                .w_full()
                .items_stretch()
                .gap(px(GRID_GAP))
                .children(
                    row_cards
                        .into_iter()
                        .map(|card| div().flex_1().min_w_0().flex().child(card)),
                )
                .children((0..filler).map(|_| div().flex_1().min_w_0()))
                .into_any_element(),
        );
        rows.extend(
            row_wide
                .into_iter()
                .map(|wide| div().w_full().min_w_0().child(wide).into_any_element()),
        );
    }
    if let Some(wide) = trailing_wide {
        rows.push(div().w_full().min_w_0().child(wide).into_any_element());
    }
    v_flex()
        .w_full()
        .gap(px(GRID_GAP))
        .children(rows)
        .into_any_element()
}

/// `ExtensionCardGroup`: a small label and count over a run of cards.
pub(crate) fn card_group(
    p: &SettingsPalette,
    label: impl Into<SharedString>,
    count: Option<usize>,
    first: bool,
    grid: AnyElement,
) -> AnyElement {
    card_group_with_note(
        p,
        label,
        count.map(|count| SharedString::from(count.to_string())),
        first,
        grid,
    )
}

/// [`card_group`] with what the group is for behind an (i) after its label.
pub(crate) fn card_group_about(
    p: &SettingsPalette,
    label: &'static str,
    about: &'static str,
    first: bool,
    grid: AnyElement,
) -> AnyElement {
    v_flex()
        .w_full()
        .when(!first, |this| this.mt(px(16.0)))
        .child(
            h_flex()
                .mx(px(2.0))
                .mb(px(8.0))
                .items_center()
                .gap(px(4.0))
                .text_size(px(13.0))
                .line_height(px(18.57))
                .text_color(hsla(p.muted))
                .child(crate::app::window::native_modal_kit::tr_text(label))
                .child(
                    InfoIcon::new(p, SharedString::from(format!("{label}-about")), about)
                        .label(crate::app::window::native_modal_kit::tr_text(label)),
                ),
        )
        .child(grid)
        .into_any_element()
}

/// [`card_group`] with any short note after the label (the On tab's "7 on").
pub(crate) fn card_group_with_note(
    p: &SettingsPalette,
    label: impl Into<SharedString>,
    note: Option<SharedString>,
    first: bool,
    grid: AnyElement,
) -> AnyElement {
    v_flex()
        .w_full()
        .when(!first, |this| this.mt(px(16.0)))
        .child(
            h_flex()
                .mx(px(2.0))
                .mb(px(8.0))
                .items_baseline()
                .gap(px(6.0))
                .text_size(px(13.0))
                .line_height(px(18.57))
                .text_color(hsla(p.muted))
                .child(crate::app::window::native_modal_kit::tr_text(label))
                .children(
                    note.map(|note| div().text_color(hsla(css_fade(p.muted, 0.7))).child(note)),
                ),
        )
        .child(grid)
        .into_any_element()
}

/// The icon tile (`.extensions-icon`): 36px on the raised tone with a hairline edge, the glyph
/// in the icon grey. `large` is the detail page's 44px tile on the panel tone.
pub(crate) fn icon_tile(p: &SettingsPalette, glyph: Option<AnyElement>, large: bool) -> AnyElement {
    let (size, radius, background) = if large {
        (44.0, MODAL_RADIUS_SECTION, p.modal.panel)
    } else {
        (36.0, MODAL_RADIUS_CONTROL, p.modal.raised)
    };
    div()
        .flex_shrink_0()
        .size(px(size))
        .p(px(if large { 8.0 } else { 6.0 }))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(radius))
        .border_1()
        .border_color(hsla(p.modal.hairline))
        .bg(hsla(background))
        .children(glyph)
        .into_any_element()
}

/// A Tabler glyph in a tile (the built-in cards, the Store's puzzle piece).
pub(crate) fn tabler_tile(p: &SettingsPalette, path: &'static str, large: bool) -> AnyElement {
    icon_tile(
        p,
        Some(settings_icon(path, 16.0, extension_icon_color(p)).into_any_element()),
        large,
    )
}

/// `ExtensionIcon`: the extension's own icon masked with the icon grey, the puzzle piece when it
/// has none, and an empty tile while it loads.
pub(crate) fn extension_icon_tile(
    p: &SettingsPalette,
    icon: Option<Arc<[u8]>>,
    has_source: bool,
    large: bool,
) -> AnyElement {
    match icon {
        Some(bytes) => icon_tile(
            p,
            Some(
                svg()
                    .data(&bytes)
                    .size_full()
                    .text_color(hsla(extension_icon_color(p)))
                    .into_any_element(),
            ),
            large,
        ),
        None if has_source => icon_tile(p, None, large),
        None => tabler_tile(p, "modals/settings/puzzle.svg", large),
    }
}

/// What an `ExtensionGridCard` shows.
pub(crate) struct GridCardSpec {
    pub(crate) id: SharedString,
    pub(crate) icon: AnyElement,
    pub(crate) control: Option<AnyElement>,
    pub(crate) leading: Option<AnyElement>,
    pub(crate) title: SharedString,
    /// A small outlined label after the title ("Beta"), like a Settings row's badge.
    pub(crate) badge: Option<SharedString>,
    pub(crate) description: SharedString,
    /// Extra content under the tile's line (the chat bar option row).
    pub(crate) extra: Option<AnyElement>,
    pub(crate) scope_summary: Option<SharedString>,
    /// The type or author ("View", "by Ghostex"): the end of the (i) tooltip.
    pub(crate) meta: SharedString,
    /// What the reader must know now (for example, a runtime's state): the line under the title.
    pub(crate) status: Option<SharedString>,
    pub(crate) actions: Vec<AnyElement>,
    pub(crate) editing: bool,
    pub(crate) enabled: bool,
    /// The card is being dragged (`.extension-grid-card-sortable[data-dragging='true']`).
    pub(crate) dragging: bool,
    /// Opens the extension's own page (its details, permissions, settings, version, remove) when
    /// the tile is clicked anywhere but its switch, its buttons and its (i).
    pub(crate) open: Option<Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
    /// The card's one switch, flipped by a click anywhere on the card (CDXC:SwitchRows
    /// 2026-11-19). `None` for a card with no switch, a second switch (its option row) or a
    /// disabled one. A card that also has `open` opens its page from its name and its Details
    /// button instead of its body.
    pub(crate) toggle: Option<RowToggle>,
    /// A Community extension's folder on GitHub: the GitHub mark after its title.
    pub(crate) source_url: Option<String>,
}

/// `keep_press` around an element that is already built (the grip, the option row under the line).
fn guard_element(element: AnyElement, wrapper: gpui::Div, guard: bool) -> AnyElement {
    if guard {
        keep_press(wrapper, true).child(element).into_any_element()
    } else {
        element
    }
}

/// Keeps a press on a tile's own controls from also opening the tile's page: the tile's click
/// listens on the mouse-down that bubbles up from them.
fn keep_press<E: gpui::InteractiveElement>(element: E, guard: bool) -> E {
    if guard {
        element.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    } else {
        element
    }
}

/// CDXC:Extensions 2026-09-24 DECISION:
/// User: every extension on the Settings Extensions page (built-in, installed, Store and the user's own views) is a card in a grid instead of a list row. One card shape serves all four so they read as one family; the switch is the state, so there is no status dot; a card that is off dims its icon.
/// CDXC:Extensions 2026-11-08 DECISION:
/// User (Q2023 on the remote tile audit page): "just show the title, and when I hover an (i) icon
/// appears next to the title; hovering it shows the details of each one in the tooltip".
/// CDXC:Extensions 2026-11-09 DECISION:
/// User, on the 116pt cards with "lots of empty space" ("gimme another look for these pls?"),
/// picked small tiles with one line of description, two to a row (Q2035 C), for every section of
/// the page (Q2039), without the "Feature · Every project" line (Q2036). A tile is the icon, the
/// title line (badge, scope label and the (i) that appears on hover, whose tooltip has the whole
/// description and the type or author), one line of description (or the status that matters now),
/// then the actions that appear on hover and the switch.
/// CDXC:Extensions 2026-11-09 DECISION:
/// User, on the Installed tab's tiles: "can't click on this to see the inner page??". A tile with a
/// page of its own (an installed extension, a Community entry) opens that page when clicked
/// anywhere but its switch, its buttons and its (i), with the pointer cursor over it; Back returns
/// to the same tab and scroll. The hover Details button it replaces is gone.
/// CDXC:Extensions 2026-11-11 DECISION:
/// User, of the one-card-per-row page and its On tab: "all extensions rows have to be same height pls. don t wrap text" (for 11.4.0). Every card's main row is `CARD_ROW_HEIGHT` tall: the name on one line (with its badge and scope label) and the description on ONE line, cut with an ellipsis, never wrapped; hovering that line shows the whole description (and the type or author) in a tooltip, like the (i). A card with a row of its own (Collab's status) shows it under a hairline as a second row of `CARD_SUB_ROW_HEIGHT`, also one line, so the list reads as an even grid. Supersedes "wraps to a second line" in the next decision.
/// CDXC:Extensions 2026-11-11 DECISION:
/// User, of the Built-in tiles two to a row: "also i dont like the 2 in a row look", with "it's super hard to tell which are disabled and which enabled" (for 11.4.0). Every card list on the Extensions page now has one card to a row (`EXTENSION_LIST_COLUMNS`), so the description gets the page's width and wraps to a second line before it is cut. A card that is off draws its title in the muted grey and its icon fainter, so on and off read at a glance with the switch. Supersedes "two to a row" in the first 2026-11-09 decision above; the rest of that tile stands.
/// CDXC:Extensions 2027-01-02 SEE-ALSO: the description is only behind the (i) again, like every explanation in Settings (the decision in fields/info.rs); the line under the title is for `status`.
/// CDXC:Extensions 2026-11-19 DECISION:
/// User: "allow me to click on the card to toggle something on and off in settings (for example on extension card to toggle it on and off)". A card with one switch (Built-in, Experimental, the user's views, an Installed extension) flips that switch from a click anywhere on it but its buttons, its (i), its GitHub mark and its grip, and from Space or Enter once focused; a screen reader reads the card as the switch. An Installed card whose body opened its page now opens it from its name (underlined on hover) and an always-shown Details chevron beside the switch. A Store card has no switch and still opens its page from its body. Supersedes "opens that page when clicked anywhere but its switch" in the 2026-11-09 decision above for cards with one switch.
pub(crate) fn grid_card(p: &SettingsPalette, spec: GridCardSpec) -> AnyElement {
    let group: SharedString = format!("extension-card-{}", spec.id).into();
    let toggle = spec.toggle;
    let toggles = toggle.is_some();
    let open: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>> = spec.open.map(Rc::from);
    // The body opens the page only while no switch claims it.
    let body_open = open.clone().filter(|_| !toggles);
    let link_open = open.filter(|_| toggles);
    let opens = body_open.is_some() || toggles;
    let hover_surface = p.raised_hover;
    let ring = p.ring;
    let editing = spec.editing;
    let enabled = spec.enabled;
    let actions = (!spec.actions.is_empty()).then(|| {
        keep_press(h_flex(), opens)
            .flex_shrink_0()
            .items_center()
            .gap(px(2.0))
            // The actions keep their room and only fade in, so the text beside them never
            // narrows and rewraps when the pointer reaches the card.
            .when(!editing, |this| {
                this.opacity(0.0)
                    .group_hover(group.clone(), |this| this.opacity(1.0))
            })
            .children(spec.actions)
    });
    let tooltip = [
        ghostex_i18n::tr(&spec.description).to_string(),
        spec.meta.to_string(),
    ]
    .into_iter()
    .filter(|text| !text.trim().is_empty())
    .collect::<Vec<_>>()
    .join("\n\n");
    let line = spec.status.clone();
    let line_id = SharedString::from(format!("extension-card-line-{}", spec.id));
    let one_line = |text: SharedString, color: gpui::Rgba| {
        div()
            .id(line_id)
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .tooltip(tooltip_text(text.clone()))
            .text_size(px(12.5))
            .line_height(px(17.0))
            .text_color(hsla(color))
            .child(crate::app::window::native_modal_kit::tr_text(text))
    };
    // One line tall: in a narrow card what doesn't fit beside the name goes to a second line, which
    // is cut off, so the badge gives way and never the name.
    let title_line = h_flex()
        .w_full()
        .min_w_0()
        .h(px(if spec.source_url.is_some() {
            22.0
        } else {
            20.0
        }))
        .flex_wrap()
        .overflow_hidden()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .id(SharedString::from(format!(
                    "extension-card-title-{}",
                    spec.id
                )))
                .min_w_0()
                .max_w_full()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(14.0))
                .line_height(px(20.0))
                .text_color(hsla(if enabled { p.foreground } else { p.muted }))
                .when_some(link_open.clone(), |this, open| {
                    keep_press(this, true)
                        .role(gpui::Role::Link)
                        .aria_label(SharedString::from(ghostex_i18n::tr_args(
                            "{title} details",
                            &[("title", &spec.title)],
                        )))
                        .cursor_pointer()
                        .hover(|this| this.underline())
                        .on_click(move |event, window, cx| {
                            cx.stop_propagation();
                            open(event, window, cx);
                        })
                })
                .child(spec.title.clone()),
        )
        .children(spec.badge.map(|badge| {
            div()
                .flex_shrink_0()
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(hsla(p.hairline))
                .text_size(px(11.0))
                .line_height(px(14.0))
                .text_color(hsla(p.muted))
                .child(crate::app::window::native_modal_kit::tr_text(badge))
        }))
        .children(spec.scope_summary.map(|summary| {
            div()
                .min_w_0()
                .flex_shrink(1.0)
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(5.0))
                .bg(hsla(p.foreground_alpha(0.08)))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(11.5))
                .line_height(px(15.0))
                .text_color(hsla(p.foreground_alpha(0.8)))
                .child(crate::app::window::native_modal_kit::tr_text(summary))
        }))
        .children(spec.source_url.map(|url| {
            github_source_button(p, format!("extension-card-github-{}", spec.id), url, 14.0)
        }))
        .when(!tooltip.is_empty(), |this| {
            this.child(
                keep_press(div(), opens).flex_shrink_0().child(
                    InfoIcon::new(
                        p,
                        SharedString::from(format!("extension-card-description-{}", spec.id)),
                        tooltip,
                    )
                    .label(spec.title.clone())
                    .in_group(group.clone()),
                ),
            )
        });
    v_flex()
        .id(SharedString::from(format!("extension-card-{}", spec.id)))
        .group(group.clone())
        .w_full()
        .min_w_0()
        .min_h(px(CARD_MIN_HEIGHT))
        .justify_center()
        .px(px(12.0))
        .py(px(10.0))
        .rounded(px(MODAL_RADIUS_SECTION))
        .border_1()
        .border_color(hsla(if editing { ring } else { p.hairline }))
        .bg(hsla(p.raised))
        .when(editing, |this| {
            this.shadow(crate::app::window::native_modal_kit::ui_focus_ring(ring))
        })
        .when(spec.dragging, |this| this.opacity(0.6))
        .map(|this| match toggle {
            Some(toggle) => this.switch_row_press_with(hover_surface, ring, false, toggle),
            None => this.hover(move |this| this.bg(hsla(hover_surface))),
        })
        .when_some(body_open, |this, open| {
            this.cursor_pointer()
                .on_click(move |event, window, cx| open(event, window, cx))
        })
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .h(px(CARD_ROW_HEIGHT))
                .flex_shrink_0()
                .items_center()
                .gap(px(10.0))
                .children(
                    spec.leading
                        .map(|leading| guard_element(leading, div().flex_shrink_0(), opens)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .when(!enabled, |this| this.opacity(0.4))
                        .child(spec.icon),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(title_line)
                        .children(line.map(|line| one_line(line, p.muted))),
                )
                .children(actions)
                .children(link_open.map(|open| details_button(p, &spec.id, open)))
                .children(spec.control.map(|control| {
                    keep_press(h_flex(), opens)
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(6.0))
                        .child(control)
                })),
        )
        .children(spec.extra.map(|extra| {
            guard_element(
                extra,
                div()
                    .w_full()
                    .min_w_0()
                    .h(px(CARD_SUB_ROW_HEIGHT))
                    .mt(px(10.0))
                    .pt(px(1.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .border_t_1()
                    .border_color(hsla(p.hairline)),
                true,
            )
        }))
        .into_any_element()
}

/// The Details chevron of a card whose body flips its switch: opens the card's page.
fn details_button(
    p: &SettingsPalette,
    id: &SharedString,
    open: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>,
) -> AnyElement {
    let hover = p.foreground_alpha(0.08);
    keep_press(div(), true)
        .id(SharedString::from(format!("extension-card-details-{id}")))
        .role(gpui::Role::Button)
        .aria_label(crate::app::window::native_modal_kit::tr_text("Details"))
        .flex_shrink_0()
        .size(px(24.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.0))
        .cursor_pointer()
        .hover(move |this| this.bg(hsla(hover)))
        .tooltip(tooltip_text("Details"))
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            open(event, window, cx);
        })
        .child(settings_icon(
            "modals/settings/chevron-right.svg",
            16.0,
            p.muted,
        ))
        .into_any_element()
}

/// `.extension-grid-card-option`: a caption and a small switch under the description.
pub(crate) fn card_option_row(
    p: &SettingsPalette,
    label: impl Into<SharedString>,
    control: impl Into<RowControl>,
) -> AnyElement {
    let label = label.into();
    let control = control.into();
    h_flex()
        .id(SharedString::from(format!("card-option-{label}")))
        .w_full()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .text_size(px(13.0))
        .line_height(px(18.57))
        .text_color(hsla(p.muted))
        .when_some(control.toggle, |row, press| {
            row.switch_row_press(switch_row_wash(p.foreground), false, press)
        })
        .child(crate::app::window::native_modal_kit::tr_text(label))
        .child(control.element)
        .into_any_element()
}

/// `.extension-grid-card-status`: the Store card's "Up to date" / "Installed vX".
pub(crate) fn card_status(p: &SettingsPalette, text: impl Into<SharedString>) -> AnyElement {
    div()
        .whitespace_nowrap()
        .text_size(px(13.0))
        .line_height(px(18.57))
        .text_color(hsla(p.muted))
        .child(crate::app::window::native_modal_kit::tr_text(text))
        .into_any_element()
}

/// `AddCustomViewCard`: the dashed last cell of "Your views".
pub(crate) fn add_view_card<V: 'static>(
    p: &SettingsPalette,
    on_click: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let hover_border = p.foreground_alpha(0.35);
    let foreground = p.foreground;
    v_flex()
        .id("extensions-add-view")
        .w_full()
        .h(px(CARD_MIN_HEIGHT))
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .rounded(px(MODAL_RADIUS_SECTION))
        .border_1()
        .border_dashed()
        .border_color(hsla(p.foreground_alpha(0.18)))
        .text_size(px(13.0))
        .line_height(px(18.57))
        .text_color(hsla(p.muted))
        .cursor_pointer()
        .hover(move |this| {
            this.border_color(hsla(hover_border))
                .text_color(hsla(foreground))
        })
        .on_click(cx.listener(move |page, _: &ClickEvent, window, cx| {
            on_click(page, window, cx);
        }))
        .child(settings_icon(icon::PLUS, 16.0, p.muted))
        .child(ghostex_i18n::tr("Add view"))
        .into_any_element()
}

/// `ExtensionEmptyState`: a 48px icon tile, a title, a description and an optional action.
pub(crate) fn empty_state(
    p: &SettingsPalette,
    glyph: &'static str,
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    action: Option<AnyElement>,
) -> AnyElement {
    v_flex()
        .w_full()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(px(10.0))
        .p(px(32.0))
        .child(
            div()
                .mb(px(4.0))
                .size(px(48.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(MODAL_RADIUS_SECTION))
                .border_1()
                .border_color(hsla(p.modal.hairline))
                .bg(hsla(p.modal.panel))
                .child(settings_icon(glyph, 24.0, p.muted)),
        )
        .child(
            div()
                .text_size(px(14.0))
                .line_height(px(20.0))
                .text_color(hsla(p.foreground))
                .child(crate::app::window::native_modal_kit::tr_text(title)),
        )
        .child(
            div()
                .max_w(px(320.0))
                .text_center()
                .text_size(px(13.0))
                .line_height(px(21.13))
                .text_color(hsla(p.muted))
                .child(crate::app::window::native_modal_kit::tr_text(description)),
        )
        .children(action.map(|action| div().mt(px(8.0)).child(action)))
        .into_any_element()
}

/// `ExtensionEmptyStateFilter`: nothing matches the page filter.
pub(crate) fn empty_state_filter<V: 'static>(
    p: &SettingsPalette,
    on_clear: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let clear = settings_sized_button(
        p,
        "extensions-clear-filters",
        "Clear filters",
        Some("modals/settings/filter-off.svg"),
        None,
        SizedButtonVariant::Outline,
        SizedButtonSize::Sm,
        false,
        None,
        on_clear,
        cx,
    );
    empty_state(
        p,
        icon::SEARCH,
        "No matching extensions",
        "Try a different search or clear one of the filters.",
        Some(clear),
    )
}

/// `.extensions-group`: one panel with hairlines between its rows (the detail page's sections).
pub(crate) fn detail_group(p: &SettingsPalette, rows: Vec<AnyElement>) -> AnyElement {
    let hairline = hsla(p.modal.hairline);
    v_flex()
        .w_full()
        .rounded(px(MODAL_RADIUS_SECTION))
        .border_1()
        .border_color(hairline)
        .bg(hsla(p.modal.panel))
        .overflow_hidden()
        .children(rows.into_iter().enumerate().map(|(index, row)| {
            div()
                .w_full()
                .when(index > 0, |this| this.border_t_1().border_color(hairline))
                .child(row)
        }))
        .into_any_element()
}

/// `ExtensionSectionLabel`: the 13px muted caption over a detail section.
pub(crate) fn section_label(p: &SettingsPalette, text: impl Into<SharedString>) -> AnyElement {
    div()
        .text_size(px(13.0))
        .line_height(px(18.57))
        .text_color(hsla(p.muted))
        .child(crate::app::window::native_modal_kit::tr_text(text))
        .into_any_element()
}
