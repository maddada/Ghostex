//! The scrolling body every Settings page renders into (`SettingsNativeScrollArea` +
//! `.settings-page-width`): the 924px column centered in the content area with 20px gutters,
//! 12px above each section and 24px between them, 80px below the last one, and the scroll
//! anchors the rail and deep links use.
use super::super::native_modal_kit::*;
use super::fields::{RoomSide, room_for};
use super::model::SettingsTabId;
use super::palette::SettingsPalette;
use super::shell::BODY_PADDING;
use super::store::{ScrollRestore, SettingsStore, SmoothScroll, scroll_top_for_child};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Bounds, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, point, px,
};
use gpui_component::{h_flex, v_flex};

/// `--settings-content-max-width`, 20% wider than the React 770px column so the page fills the
/// 20% bigger window (CDXC:Settings 2026-10-14 in app/model/app_modal_kind.rs) instead of
/// floating in it with empty bands on both sides.
pub(crate) const CONTENT_MAX_WIDTH: f32 = 924.0;
/// `--settings-content-inline-padding`.
pub(crate) const CONTENT_GUTTER: f32 = 20.0;

/// One child of a page: a section (with the anchor id the rail and deep links scroll to) or any
/// other block (a separator, the Reset to defaults button).
pub(crate) struct PageBlock {
    pub(crate) anchor: Option<String>,
    pub(crate) element: AnyElement,
    /// Space above it: 12px for a section (`.settings-list-section { margin-top: 0.75rem }`).
    pub(crate) margin_top: f32,
}

impl PageBlock {
    pub(crate) fn section(anchor: impl Into<String>, element: impl IntoElement) -> Self {
        Self {
            anchor: Some(anchor.into()),
            element: element.into_any_element(),
            margin_top: 12.0,
        }
    }

    pub(crate) fn plain(element: impl IntoElement) -> Self {
        Self {
            anchor: None,
            element: element.into_any_element(),
            margin_top: 0.0,
        }
    }
}

/// Height of every page's title row, with or without a computer to pick in it, so the title and
/// the line under it stand in the same place on every page.
pub(crate) const TITLE_ROW_HEIGHT: f32 = 34.0;
/// Space between the title row and the line under it.
///
/// CDXC:Settings 2026-12-28 DECISION:
/// User: "pls bit more space here", about the line right under "Agents on [Mac16 ⌄]". The same on every page, also where the title has no computer to pick.
pub(crate) const INTRO_GAP: f32 = 8.0;
/// Space above the page's own title row, below the search field.
const HEADER_TOP: f32 = 16.0;

/// The page's intro: the catalog's line.
fn page_intro(tab: SettingsTabId) -> Option<String> {
    ghostex_settings_catalog::page_intro(tab.id()).map(str::to_string)
}

/// A drawn preview a page keeps in view while only its rows scroll: above the rows across the
/// page (Chat Box, Chat Transcript, small Experience windows) or on the left (Sidebar, Experience).
///
/// CDXC:Settings 2026-12-10 DECISION:
/// User: "please make the settings all below the chat box demo / and also please make the below part scroll while the chat box demo stays shown up top sticky / do same thing in experience and in sidebar thing also (sidebar can stay on the left tho but only settings scorll)". The preview and the page title sit outside the scroll area, so only the rows (and the Power User Flags fold) scroll. Supersedes the same day's preview that slid along beside the rows (look_preview.rs, deleted).
pub(crate) enum PinnedPreview {
    Top(AnyElement),
    Left(AnyElement),
}

/// The gap between a pinned preview and the rows.
const PINNED_GAP: f32 = 16.0;

/// The page's title with its one-line intro under it (`ghostex_settings_catalog::page_intro`).
///
/// CDXC:Settings 2026-11-08 DECISION:
/// User (Q1712 "Page title and line"): every Settings page shows its title with a one-line intro under it, no card; the lines are the catalog's (packages/settings-catalog/src/intros.rs).
pub(crate) fn page_header(
    tab: SettingsTabId,
    p: &SettingsPalette,
    intro: Option<String>,
) -> gpui::Div {
    page_head(
        tab,
        p,
        intro.map(|intro| intro_line(p, &intro).into_any_element()),
    )
}

/// [`page_header`] with the line under the title already drawn ([`head_line`]).
fn page_head(tab: SettingsTabId, p: &SettingsPalette, line: Option<AnyElement>) -> gpui::Div {
    v_flex()
        .w_full()
        .px(px(2.0))
        .gap(px(INTRO_GAP))
        .child(
            gpui_component::h_flex()
                .min_h(px(TITLE_ROW_HEIGHT))
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(20.0))
                        .line_height(px(26.0))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(hsla(p.foreground))
                        .child(ghostex_i18n::tr(tab.title())),
                )
                .when_some(tab.badge(), |line, badge| {
                    line.child(super::fields::title_badge(badge, p))
                }),
        )
        .children(line)
}

pub(crate) fn intro_line(p: &SettingsPalette, intro: &str) -> gpui::Div {
    div()
        .text_size(px(13.5))
        .line_height(px(19.0))
        .text_color(hsla(p.muted))
        .child(ghostex_i18n::tr(intro).to_string())
}

/// The line under a page's title: its intro, or in the intro's room why the page couldn't be read
/// (`say_unread` in fields/steady.rs).
fn head_line(
    p: &SettingsPalette,
    intro: Option<String>,
    unread: Option<AnyElement>,
) -> Option<AnyElement> {
    let intro = intro.map(|intro| intro_line(p, &intro).into_any_element());
    match (unread, intro) {
        (Some(unread), Some(intro)) => {
            Some(room_for(RoomSide::Start, Some(unread), vec![intro]).into_any_element())
        }
        (unread, intro) => unread.or(intro),
    }
}

/// The page's own header: its title and the line under it, or that line alone while the window keeps the
/// title and its computer above the page (computer_title.rs).
fn own_header(
    tab: SettingsTabId,
    p: &SettingsPalette,
    line: Option<AnyElement>,
    titled: bool,
) -> Option<gpui::Div> {
    if !titled {
        return Some(page_head(tab, p, line));
    }
    line.map(|line| div().w_full().px(px(2.0)).child(line))
}

/// Space above [`own_header`]: under the window's title row, or under the search field.
fn header_top(titled: bool) -> f32 {
    if titled { INTRO_GAP } else { HEADER_TOP }
}

/// The header as the page's first block, above the first section, whose own extra top space it
/// takes over.
fn with_page_header(
    tab: SettingsTabId,
    p: &SettingsPalette,
    line: Option<AnyElement>,
    titled: bool,
    blocks: Vec<PageBlock>,
) -> Vec<PageBlock> {
    let Some(header) = own_header(tab, p, line, titled) else {
        return blocks;
    };
    let mut blocks = blocks;
    // Pages add 20px over their first section's own 12px; the header takes that place now.
    if let Some(first) = blocks.first_mut() {
        first.margin_top = first.margin_top.min(12.0);
    }
    let mut out = Vec::with_capacity(blocks.len() + 1);
    out.push(PageBlock {
        anchor: None,
        element: header.into_any_element(),
        margin_top: header_top(titled),
    });
    out.extend(blocks);
    out
}

/// `getMostlyVisibleSettingsSectionId`: the anchor with the most height in the viewport, ties to
/// the one nearest the viewport's center.
fn mostly_visible(
    anchors: &[(String, Bounds<Pixels>)],
    viewport: Bounds<Pixels>,
) -> Option<String> {
    let viewport_center = f32::from(viewport.origin.y) + f32::from(viewport.size.height) / 2.0;
    let mut best: Option<(f32, f32, &String)> = None;
    for (id, bounds) in anchors {
        let top = f32::from(bounds.origin.y);
        let bottom = top + f32::from(bounds.size.height);
        let visible = (bottom.min(f32::from(viewport.origin.y + viewport.size.height))
            - top.max(f32::from(viewport.origin.y)))
        .max(0.0);
        if visible <= 0.0 {
            continue;
        }
        let distance = ((top + bottom) / 2.0 - viewport_center).abs();
        let better = match best {
            None => true,
            Some((best_visible, best_distance, _)) => {
                visible > best_visible || (visible == best_visible && distance < best_distance)
            }
        };
        if better {
            best = Some((visible, distance, id));
        }
    }
    best.map(|(_, _, id)| id.clone())
}

/// The page body: registers `blocks`' anchors with the store, restores the page's remembered
/// scroll position on its first frame, applies a pending section scroll once the sections are
/// laid out, and after each scroll reports it and the section mostly in view.
///
/// CDXC:Settings 2026-10-08 WHY:
/// The scrollbar is the scroll area's sibling, never its child. GPUI offsets every child of a scrolling element by the scroll offset, so the bar `.vertical_scrollbar` mounted inside the scrolling div moved its own track with the content: a thumb drag fed that shift back into the offset and lost the pointer, and once scrolled the bar drew outside the viewport. Every other modal already mounts it beside the scroll area.
pub(crate) fn settings_page(
    store: &Entity<SettingsStore>,
    tab: SettingsTabId,
    p: &SettingsPalette,
    blocks: Vec<PageBlock>,
    cx: &mut App,
) -> AnyElement {
    settings_page_with(store, tab, p, None, false, blocks, cx)
}

/// `settings_page` for a page opened from a row of this one (fields/sub_page.rs): its first block
/// is its own title row with the way back, so the page's title and intro stay away.
pub(crate) fn settings_sub_page(
    store: &Entity<SettingsStore>,
    tab: SettingsTabId,
    p: &SettingsPalette,
    blocks: Vec<PageBlock>,
    cx: &mut App,
) -> AnyElement {
    settings_page_with(store, tab, p, None, true, blocks, cx)
}

/// `settings_page` with a preview kept in view outside the scroll area (`PinnedPreview`).
pub(crate) fn settings_page_pinned(
    store: &Entity<SettingsStore>,
    tab: SettingsTabId,
    p: &SettingsPalette,
    pinned: Option<PinnedPreview>,
    blocks: Vec<PageBlock>,
    cx: &mut App,
) -> AnyElement {
    settings_page_with(store, tab, p, pinned, false, blocks, cx)
}

fn settings_page_with(
    store: &Entity<SettingsStore>,
    tab: SettingsTabId,
    p: &SettingsPalette,
    pinned: Option<PinnedPreview>,
    sub_page: bool,
    blocks: Vec<PageBlock>,
    cx: &mut App,
) -> AnyElement {
    let intro = page_intro(tab);
    let titled = super::computer_title::draws_title(store.read(cx), tab);
    let mut blocks = blocks;
    if let Some((text, offline)) = super::fields::primary_line::take_followed_banner(cx) {
        blocks.insert(0, PageBlock::plain(followed_banner(p, text, offline)));
    }
    let mut unread = super::fields::take_unread(cx);
    let own_title = sub_page
        || (pinned.is_none()
            && matches!(
                tab,
                SettingsTabId::Accounts | SettingsTabId::MacPermissions | SettingsTabId::Remote
            ));
    if own_title && let Some(line) = unread.take() {
        // The page draws its title itself, so there is no grey line whose room this can take.
        blocks.insert(blocks.len().min(1), PageBlock::plain(line));
    }
    let line = head_line(p, intro, unread);
    let (blocks, header) = if sub_page {
        let mut blocks = blocks;
        if let Some(first) = blocks.first_mut() {
            first.margin_top = header_top(titled);
        }
        if let Some(second) = blocks.get_mut(1) {
            second.margin_top = 0.0;
        }
        (blocks, None)
    } else if pinned.is_some() {
        (blocks, own_header(tab, p, line, titled))
    } else if tab == SettingsTabId::Remote && store.read(cx).request().preview_state.is_none() {
        // Outside a preview the app draws Your devices and its title, and the title over what a
        // search of Devices found (native_sidebar/device_checks/controls.rs).
        (blocks, None)
    } else if matches!(tab, SettingsTabId::Accounts | SettingsTabId::MacPermissions)
        && !blocks.is_empty()
    {
        // Accounts owns its title row: focused tasks replace it with Back. So does macOS
        // Permissions: which Mac it shows is picked beside the title.
        let mut blocks = blocks;
        blocks[0].margin_top = if titled {
            12.0
        } else if tab == SettingsTabId::MacPermissions
            && super::computer_title::names_computers(store.read(cx))
        {
            // Where the window draws the other pages' titles.
            super::computer_title::TITLE_TOP
        } else {
            HEADER_TOP
        };
        (blocks, None)
    } else {
        (with_page_header(tab, p, line, titled, blocks), None)
    };
    let left = matches!(pinned, Some(PinnedPreview::Left(_)));
    let (handle, tracker, store_epoch) = store.update(cx, |store, _| {
        (
            store.scroll_handle(tab),
            store.tracker(tab),
            store.content_epoch(),
        )
    });
    let anchors: Vec<Option<String>> = blocks.iter().map(|block| block.anchor.clone()).collect();
    tracker.borrow_mut().children = anchors.clone();
    let store_for_prepaint = store.clone();
    let prepaint_handle = handle.clone();
    let viewport = handle.bounds();
    let viewport_w = f32::from(viewport.size.width);
    let viewport_h = f32::from(viewport.size.height);
    let scroll_top = (-f32::from(handle.offset().y)).max(0.0);
    let cached_heights = {
        let t = tracker.borrow();
        if t.block_heights.len() == blocks.len()
            && (t.block_width - viewport_w).abs() < 0.5
            && t.content_epoch == store_epoch
            && viewport_h > 0.0
        {
            Some(t.block_heights.clone())
        } else {
            None
        }
    };
    let mut cursor_y = 0.0f32;
    let children: Vec<_> = blocks
        .into_iter()
        .enumerate()
        .map(|(index, block)| {
            if index > 0 {
                cursor_y += 24.0;
            }
            cursor_y += block.margin_top;
            let skip = cached_heights.as_ref().and_then(|heights| {
                let h = heights[index];
                let top = cursor_y;
                let bottom = top + h;
                cursor_y = bottom;
                let visible =
                    bottom >= scroll_top - 300.0 && top <= scroll_top + viewport_h + 300.0;
                (block.anchor.is_some() && !visible && h > 0.0).then_some(h)
            });
            let wrapper = div()
                .w_full()
                .max_w(px(CONTENT_MAX_WIDTH))
                .flex_shrink_0()
                // A negative margin joins a block to the one above it (Themes' Customize this look).
                .when(block.margin_top != 0.0, |this| {
                    this.mt(px(block.margin_top))
                });
            if let Some(h) = skip {
                wrapper.h(px(h))
            } else {
                wrapper.child(block.element)
            }
        })
        .collect();
    let column = v_flex()
        .w_full()
        .items_center()
        .pl(px(if left { PINNED_GAP } else { CONTENT_GUTTER }))
        // The scroll area reaches over the window's right padding (see `modal_edge_scrollbar`).
        .pr(px(CONTENT_GUTTER + BODY_PADDING))
        .pb(px(80.0))
        .gap(px(24.0))
        .on_children_prepainted(
            move |bounds: Vec<Bounds<Pixels>>, window: &mut Window, cx: &mut App| {
                let viewport = prepaint_handle.bounds();
                {
                    let mut t = tracker.borrow_mut();
                    t.block_heights = bounds.iter().map(|b| f32::from(b.size.height)).collect();
                    t.block_width = f32::from(viewport.size.width);
                    t.content_epoch = store_epoch;
                }
                let offset = prepaint_handle.offset();
                let restore =
                    store_for_prepaint.update(cx, |store, _| store.take_scroll_restore(tab));
                let opens = restore.is_some();
                if let Some(top) = restore.filter(|top| *top > 0.0) {
                    tracker.borrow_mut().restoring = Some(ScrollRestore::new(top));
                }
                let restoring = tracker.borrow().restoring;
                if let Some(mut restore) = restoring {
                    let current = -f32::from(offset.y);
                    let user_scrolled = restore
                        .last
                        .is_some_and(|last| (current - last).abs() > 0.5);
                    if user_scrolled || tracker.borrow().pending_scroll.is_some() {
                        // The wheel, a rail click or a deep link takes over.
                        tracker.borrow_mut().restoring = None;
                    } else {
                        let max = f32::from(prepaint_handle.max_offset().y).max(0.0);
                        let target = restore.top.min(max);
                        let reached = max + 0.5 >= restore.top;
                        restore.last = Some(target);
                        let waiting = !reached && web_time::Instant::now() < restore.until;
                        let mut tracker = tracker.borrow_mut();
                        tracker.restoring = waiting.then_some(restore);
                        tracker.last_offset = Some(-target);
                        drop(tracker);
                        if (current - target).abs() > 0.5 {
                            prepaint_handle.set_offset(point(offset.x, px(-target)));
                            // `refresh` does nothing while the window draws.
                            window.request_animation_frame();
                        }
                        return;
                    }
                }
                let pending = tracker.borrow_mut().pending_scroll.take();
                if let Some(section) = pending
                    && let Some(child) = anchors
                        .iter()
                        .position(|anchor| anchor.as_deref() == Some(section.as_str()))
                        .and_then(|index| bounds.get(index))
                {
                    // Rail clicks, search results and deep links all `scrollIntoView` smoothly. A
                    // page that opens at a link stands there at once.
                    let from = -f32::from(offset.y);
                    let to = scroll_top_for_child(&prepaint_handle, *child);
                    if opens {
                        prepaint_handle.set_offset(point(offset.x, px(-to)));
                        window.request_animation_frame();
                    } else {
                        tracker.borrow_mut().smooth = Some(SmoothScroll::new(from, to));
                        window.request_animation_frame();
                    }
                }
                let smooth = tracker.borrow().smooth;
                if let Some(mut smooth) = smooth {
                    let current = -f32::from(prepaint_handle.offset().y);
                    if (current - smooth.last).abs() > 0.5 {
                        // The user scrolled over it: the wheel wins, as in Chromium.
                        tracker.borrow_mut().smooth = None;
                    } else {
                        let (top, done) = smooth.sample();
                        prepaint_handle.set_offset(point(offset.x, px(-top)));
                        smooth.last = top;
                        tracker.borrow_mut().smooth = (!done).then_some(smooth);
                        window.request_animation_frame();
                    }
                }
                // `bounds` were laid out at `offset`; an offset set above shows next frame.
                let offset_y = f32::from(offset.y);
                let scrolled = tracker
                    .borrow()
                    .last_offset
                    .is_some_and(|last| (last - offset_y).abs() > 0.5);
                tracker.borrow_mut().last_offset = Some(offset_y);
                if !scrolled {
                    return;
                }
                let visible: Vec<(String, Bounds<Pixels>)> = anchors
                    .iter()
                    .zip(bounds.iter())
                    .filter_map(|(anchor, bounds)| anchor.clone().map(|anchor| (anchor, *bounds)))
                    .collect();
                let active = mostly_visible(&visible, viewport);
                let changed = active.is_some() && tracker.borrow().active != active;
                store_for_prepaint.update(cx, |store, cx| {
                    store.page_scrolled(tab, cx);
                    if changed {
                        tracker.borrow_mut().active = active.clone();
                        cx.notify();
                    }
                });
            },
        )
        .children(children);
    let scroll = div()
        .relative()
        .size_full()
        .child(
            div()
                .id(SharedString::from(format!("settings-page-{}", tab.id())))
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&handle)
                .child(column),
        )
        .child(modal_edge_scrollbar(&handle));
    let (Some(pinned), Some(header)) = (pinned, header) else {
        return scroll.into_any_element();
    };
    pinned_page(
        pinned,
        header.into_any_element(),
        header_top(titled),
        scroll.into_any_element(),
    )
}

/// The least the rows keep under a preview that is above them.
const ROWS_UNDER_PREVIEW: f32 = 160.0;

/// The title, the preview and the rows that scroll, in the height the window has left for them.
///
/// CDXC:Settings 2026-12-30 DECISION:
/// User: "fix pls", about the line under the Sidebar preview lying on "1 match in extensions" at the foot of a search. The matches take their height from the page, so the preview gets lower with it and the line under it keeps its place; nothing here reaches past the page's end.
fn pinned_page(
    pinned: PinnedPreview,
    header: AnyElement,
    top: f32,
    scroll: AnyElement,
) -> AnyElement {
    // The page's centered column, as the scrolled blocks have it.
    let centered = |column: gpui::Div| {
        v_flex()
            .w_full()
            .min_h_0()
            .items_center()
            .pl(px(CONTENT_GUTTER))
            .pr(px(CONTENT_GUTTER + BODY_PADDING))
            .child(
                column
                    .w_full()
                    .min_h_0()
                    .max_w(px(CONTENT_MAX_WIDTH))
                    .pt(px(top)),
            )
    };
    let header = div().w_full().flex_shrink_0().child(header);
    match pinned {
        PinnedPreview::Top(preview) => v_flex()
            .size_full()
            .overflow_hidden()
            .child(centered(
                v_flex()
                    .gap(px(PINNED_GAP))
                    .child(header)
                    .child(v_flex().w_full().min_h_0().child(preview)),
            ))
            // 12px here and the first section's own 12px: 24px under the preview.
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h(px(ROWS_UNDER_PREVIEW))
                    .pt(px(12.0))
                    .child(scroll),
            )
            .into_any_element(),
        PinnedPreview::Left(preview) => v_flex()
            .size_full()
            .overflow_hidden()
            .child(centered(v_flex().child(header)).flex_shrink_0())
            .child(
                h_flex()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    // The page's 24px between the header and the first section.
                    .pt(px(24.0))
                    .justify_center()
                    .child(
                        h_flex()
                            .size_full()
                            .max_w(px(CONTENT_MAX_WIDTH + 2.0 * CONTENT_GUTTER + BODY_PADDING))
                            .items_start()
                            .pl(px(CONTENT_GUTTER))
                            .child(
                                v_flex()
                                    .flex_shrink_0()
                                    .h_full()
                                    // The preview's top lines up with the first section's (12px).
                                    .py(px(12.0))
                                    .child(preview),
                            )
                            .child(div().flex_1().min_w_0().h_full().child(scroll)),
                    ),
            )
            .into_any_element(),
    }
}

/// A preview and the line under it. In a lower room the preview gets lower, never the line.
pub(crate) fn preview_with_caption(preview: AnyElement, caption: AnyElement) -> gpui::Div {
    v_flex()
        .min_h_0()
        .gap(px(10.0))
        .child(preview)
        .child(div().flex_shrink_0().px(px(4.0)).child(caption))
}

/// The page's own hairline (`<Separator className='bg-border' />`).
pub(crate) fn page_separator(p: &SettingsPalette) -> AnyElement {
    div()
        .w_full()
        .h(px(1.0))
        .bg(hsla(p.hairline))
        .into_any_element()
}

/// The one line a page shows about the main computer when some of its settings follow it
/// (CDXC:SettingsSync 2026-12-19 in fields/row.rs).
fn followed_banner(p: &SettingsPalette, text: String, _offline: bool) -> AnyElement {
    gpui_component::h_flex()
        .w_full()
        .gap(px(8.0))
        .items_center()
        .px(px(14.0))
        .py(px(10.0))
        .rounded(px(10.0))
        .border_1()
        .border_color(hsla(p.hairline))
        .child(super::fields::row::settings_icon(
            "modals/settings/device-desktop.svg",
            14.0,
            p.muted,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(hsla(p.muted))
                .child(crate::app::window::native_modal_kit::tr_text(text)),
        )
        .into_any_element()
}

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod tests {
    use super::*;

    /// Why something couldn't be read, on one line, where a text of two or more lines stood: under the
    /// page's title and under a section's.
    #[gpui::test]
    fn an_error_keeps_the_room_of_the_text_it_replaces(cx: &mut gpui::TestAppContext) {
        use super::super::fields::settings_section_unread;
        let (store, _host) = super::super::tabs::sync::tests::settings(cx);
        let p = store.read_with(cx, |store, _| store.palette());
        let cx = cx.add_empty_window();
        let text =
            "Words that need more than one line in a window as small as this one is. ".repeat(3);
        let mut ends = |unread: bool| {
            let text = text.clone();
            cx.draw(
                gpui::Point::default(),
                gpui::size(px(500.0), px(600.0)),
                move |_, _| {
                    let error = || unread.then(|| div().h(px(19.0)).w_full().into_any_element());
                    let part = |name: &'static str| div().debug_selector(move || name.into());
                    let section = settings_section_unread(
                        &p,
                        "Tools",
                        Some(text.clone().into()),
                        error(),
                        None,
                        vec![div().h(px(40.0)).into_any_element()],
                    );
                    v_flex()
                        .w_full()
                        .child(part("head").children(head_line(&p, Some(text), error())))
                        .child(part("section").children(section))
                },
            );
            ["head", "section"].map(|name| cx.debug_bounds(name).expect("drawn").size.height)
        };
        let words = ends(false);
        assert!(
            words[0] >= px(2.0 * 19.0),
            "the text has more than one line"
        );
        assert_eq!(ends(true), words);
    }

    /// Where the preview, the line under it and the rows end in a page `height` high.
    fn ends(cx: &mut gpui::VisualTestContext, left: bool, height: f32) -> [f32; 3] {
        let size = gpui::size(px(900.0), px(height));
        cx.draw(gpui::Point::default(), size, move |_, _| {
            let part = |name: &'static str| div().w_full().debug_selector(move || name.into());
            let column = preview_with_caption(
                part("preview")
                    .h(px(400.0))
                    .min_h_0()
                    .overflow_hidden()
                    .into_any_element(),
                part("line").h(px(17.0)).into_any_element(),
            )
            .w(px(340.0))
            .into_any_element();
            div().size_full().child(pinned_page(
                if left {
                    PinnedPreview::Left(column)
                } else {
                    PinnedPreview::Top(column)
                },
                div().h(px(60.0)).into_any_element(),
                16.0,
                part("rows").h_full().into_any_element(),
            ))
        });
        ["preview", "line", "rows"]
            .map(|name| f32::from(cx.debug_bounds(name).expect("drawn").bottom()))
    }

    #[gpui::test]
    fn the_line_under_a_preview_stays_inside_the_page(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        for left in [true, false] {
            for height in [900.0, 560.0, 480.0, 380.0] {
                let [preview, line, rows] = ends(cx, left, height);
                assert_eq!(line - preview, 27.0, "left {left}, {height}px");
                assert!(line <= height && rows <= height, "left {left}, {height}px");
                assert!(left || rows - line >= ROWS_UNDER_PREVIEW, "{height}px");
            }
        }
        // With room enough the preview has its full height.
        let [preview, ..] = ends(cx, true, 900.0);
        assert_eq!(preview, 16.0 + 60.0 + 24.0 + 12.0 + 400.0);
        let [preview, ..] = ends(cx, false, 900.0);
        assert_eq!(preview, 16.0 + 60.0 + PINNED_GAP + 400.0);
    }
}
