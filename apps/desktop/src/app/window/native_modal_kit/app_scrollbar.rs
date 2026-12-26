//! The app's scrollbar: one hairline look and one rule for when it shows, shared by the chat, Settings, the
//! sidebar's session list, Quick Access (and the retired Search by Prompt window's code), the Beads board and details, the Files body and the
//! terminal (which paints its own bar with these numbers).
//!
//! CDXC:DesignSystem 2026-12-05 DECISION:
//! User, answering the #1153 page (Windows scrollbars ignored "Always show scrollbars"): a Ghostex setting that starts on the system's choice (Settings > Interface > Window & layout > Scrollbars: System, Always or While scrolling; default System), the hairline look (3px at rest, growing to 8px when the pointer comes near), in all six places (chat; Settings, its page and list; the sidebar's session list; Search by Prompt and Quick Access; the Beads board and details; the terminal). System means always shown when Windows "Always show scrollbars", macOS "Show scroll bars: Always" or GNOME overlay scrolling off says so, and only while scrolling otherwise; a change in the system or the setting applies without a restart. The chat follows the setting like every other place (the question whether the chat keeps its only-while-scrolling rule was skipped), which supersedes the "only when the user scrolls" part of CDXC:SessionChat 2026-09-21 in native_chat/scrollbar.rs whenever the bar is set to always show. Short menus and popups keep their own bars.
//! SEE-ALSO: app/scrollbar_system.rs (the system read on the desktop), helpers/project/colors.rs (`refresh_scrollbars_setting` on every settings change), terminal_element.rs (`layout_scrollbar`), packages/settings-catalog (`scrollbars`, `SCROLLBARS_OPTIONS`).
//!
//! Pure gpui, gpui-component and serde_json (no `crate::*`), like the rest of this kit, so the preview binaries can include it.

use gpui::{Hsla, Pixels, px, rgb};
use gpui_component::scroll::{Scrollbar, ScrollbarHandle, ScrollbarMode, ScrollbarStyles};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

/// The settings key of Settings > Interface > Window & layout > Scrollbars.
pub(crate) const SCROLLBARS_SETTING: &str = "scrollbars";

/// The hairline's width at rest.
pub(crate) const APP_SCROLLBAR_REST_WIDTH: f32 = 3.0;
/// Its width while the pointer is near it (anywhere on the bar's strip) or drags it.
pub(crate) const APP_SCROLLBAR_NEAR_WIDTH: f32 = 8.0;
/// The gap between the bar and the edge it runs along.
pub(crate) const APP_SCROLLBAR_EDGE_GAP: f32 = 2.0;
/// The strip along the edge that the bar takes the pointer in: the pointer there brings the bar up and widens it, and
/// a press there goes to the bar. The widened thumb plus its gap.
pub(crate) const APP_SCROLLBAR_STRIP: f32 = 12.0;
/// The shortest the thumb gets.
const APP_SCROLLBAR_MIN_THUMB: f32 = 32.0;

/// Settings > Interface > Window & layout > Scrollbars.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScrollbarsChoice {
    /// Follow the computer: always shown when it says so, else only while scrolling.
    System,
    Always,
    WhileScrolling,
}

impl ScrollbarsChoice {
    pub(crate) fn from_setting(value: Option<&str>) -> Self {
        match value {
            Some("always") => Self::Always,
            Some("scrolling") => Self::WhileScrolling,
            _ => Self::System,
        }
    }

    fn code(self) -> u8 {
        match self {
            Self::System => 0,
            Self::Always => 1,
            Self::WhileScrolling => 2,
        }
    }

    fn from_code(code: u8) -> Self {
        match code {
            1 => Self::Always,
            2 => Self::WhileScrolling,
            _ => Self::System,
        }
    }
}

static SCROLLBARS_CHOICE: AtomicU8 = AtomicU8::new(0);
/// The computer asks for scrollbars that always show (read by the host, `note_system_scrollbars_always`).
static SYSTEM_ALWAYS: AtomicBool = AtomicBool::new(false);
/// The app is in light mode, so the hairline is drawn dark.
static LIGHT: AtomicBool = AtomicBool::new(false);

/// The Scrollbars setting as last stored.
pub(crate) fn scrollbars_choice() -> ScrollbarsChoice {
    ScrollbarsChoice::from_code(SCROLLBARS_CHOICE.load(Ordering::Relaxed))
}

/// Stores the Scrollbars setting. Returns true when it changed what the bars do, so the caller redraws.
pub(crate) fn set_scrollbars_choice(choice: ScrollbarsChoice) -> bool {
    let before = app_scrollbars_always_shown();
    SCROLLBARS_CHOICE.store(choice.code(), Ordering::Relaxed);
    before != app_scrollbars_always_shown()
}

/// Reads Scrollbars from the settings object (System when unset: the catalog default). Returns true when it
/// changed what the bars do.
pub(crate) fn refresh_scrollbars_setting(
    object: &serde_json::Map<String, serde_json::Value>,
) -> bool {
    set_scrollbars_choice(ScrollbarsChoice::from_setting(
        object
            .get(SCROLLBARS_SETTING)
            .and_then(serde_json::Value::as_str),
    ))
}

/// Stores the computer's answer. Returns true when it changed what the bars do, so the caller redraws.
pub(crate) fn note_system_scrollbars_always(always: bool) -> bool {
    let before = app_scrollbars_always_shown();
    SYSTEM_ALWAYS.store(always, Ordering::Relaxed);
    before != app_scrollbars_always_shown()
}

/// Draws the hairline for a light or a dark app.
pub(crate) fn set_app_scrollbar_light(light: bool) {
    LIGHT.store(light, Ordering::Relaxed);
}

/// Whether the app (the window's chrome) is light, which the hairline follows by default.
pub(crate) fn app_scrollbar_light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}

/// Whether every app scrollbar shows all the time (else only while its content scrolls or the pointer is on it).
pub(crate) fn app_scrollbars_always_shown() -> bool {
    match ScrollbarsChoice::from_code(SCROLLBARS_CHOICE.load(Ordering::Relaxed)) {
        ScrollbarsChoice::Always => true,
        ScrollbarsChoice::WhileScrolling => false,
        ScrollbarsChoice::System => SYSTEM_ALWAYS.load(Ordering::Relaxed),
    }
}

/// The show mode every app scrollbar uses. While scrolling is gpui-component's Hover mode: the bar shows while its list
/// moves and while the pointer is on its strip, as the Settings row says.
pub(crate) fn app_scrollbar_mode() -> ScrollbarMode {
    if app_scrollbars_always_shown() {
        ScrollbarMode::Always
    } else {
        ScrollbarMode::Hover
    }
}

/// The hairline's colour at rest and while the pointer is near or drags it.
pub(crate) fn app_scrollbar_colors(light: bool) -> (Hsla, Hsla) {
    let ink: Hsla = rgb(if light { 0x000000 } else { 0xffffff }).into();
    if light {
        (ink.opacity(0.32), ink.opacity(0.50))
    } else {
        (ink.opacity(0.40), ink.opacity(0.60))
    }
}

/// The hairline's colours for the app's current appearance.
pub(crate) fn app_scrollbar_current_colors() -> (Hsla, Hsla) {
    app_scrollbar_colors(LIGHT.load(Ordering::Relaxed))
}

/// `app_vertical_scrollbar` for a list whose rows reach closer to the edge than the bar's strip:
/// `margin` is the room between the rows and the edge, `over` how much of the rows' empty right end
/// the bar may also take. At rest the hairline lies in the margin (flush to the edge when that is
/// all it holds); it widens only into those two.
#[track_caller]
pub(crate) fn app_vertical_scrollbar_beside<H: ScrollbarHandle + Clone>(
    handle: &H,
    margin: f32,
    over: f32,
) -> Scrollbar {
    let strip = (margin + over).clamp(APP_SCROLLBAR_REST_WIDTH, APP_SCROLLBAR_STRIP);
    let gap = ((margin - APP_SCROLLBAR_REST_WIDTH) / 2.0)
        .floor()
        .clamp(0.0, APP_SCROLLBAR_EDGE_GAP);
    let near_width = APP_SCROLLBAR_NEAR_WIDTH.min(strip - gap);
    let near_radius = px(near_width / 2.0);
    app_vertical_scrollbar(handle).styles(|styles| {
        styles
            .track(|track| track.width(px(strip)))
            .thumb(|thumb| thumb.inset(px(gap)))
            .thumb_hover(|thumb| {
                thumb
                    .width(px(near_width))
                    .inset(px(gap))
                    .radius(near_radius)
            })
            .thumb_active(|thumb| {
                thumb
                    .width(px(near_width))
                    .inset(px(gap))
                    .radius(near_radius)
            })
    })
}

fn hairline_styles(styles: ScrollbarStyles, rest: Hsla, near: Hsla) -> ScrollbarStyles {
    let gap: Pixels = px(APP_SCROLLBAR_EDGE_GAP);
    let rest_width = px(APP_SCROLLBAR_REST_WIDTH);
    let near_width = px(APP_SCROLLBAR_NEAR_WIDTH);
    let min = px(APP_SCROLLBAR_MIN_THUMB);
    styles
        .track(|track| track.width(px(APP_SCROLLBAR_STRIP)))
        .thumb(|thumb| {
            thumb
                .bg(rest)
                .width(rest_width)
                .inset(gap)
                .radius(rest_width / 2.0)
                .min_length(min)
        })
        .thumb_hover(|thumb| {
            thumb
                .bg(near)
                .width(near_width)
                .inset(gap)
                .radius(near_width / 2.0)
                .min_length(min)
        })
        .thumb_active(|thumb| {
            thumb
                .bg(near)
                .width(near_width)
                .inset(gap)
                .radius(near_width / 2.0)
                .min_length(min)
        })
}

/// Gives a gpui-component scrollbar (vertical or horizontal) the app's look and show rule.
pub(crate) fn app_scrollbar(scrollbar: Scrollbar) -> Scrollbar {
    let (rest, near) = app_scrollbar_current_colors();
    app_scrollbar_with_colors(scrollbar, rest, near)
}

/// `app_scrollbar` for a surface with a light or dark look of its own (the chat follows its own
/// theme, the Beads board its palette), not the window's.
pub(crate) fn app_scrollbar_for(scrollbar: Scrollbar, light: bool) -> Scrollbar {
    let (rest, near) = app_scrollbar_colors(light);
    app_scrollbar_with_colors(scrollbar, rest, near)
}

fn app_scrollbar_with_colors(scrollbar: Scrollbar, rest: Hsla, near: Hsla) -> Scrollbar {
    scrollbar
        .mode(app_scrollbar_mode())
        .widen_on_bar_hover()
        .styles(|styles| hairline_styles(styles, rest, near))
}

/// `app_vertical_scrollbar` for a surface with a light or dark look of its own.
#[track_caller]
pub(crate) fn app_vertical_scrollbar_for<H: ScrollbarHandle + Clone>(
    handle: &H,
    light: bool,
) -> Scrollbar {
    app_scrollbar_for(Scrollbar::vertical(handle), light)
}

/// The app's vertical scrollbar. Mount it beside the scroll area, never inside it (GPUI moves a scrolling
/// element's children with its offset), and keep a gutter of `APP_SCROLLBAR_STRIP` free of controls along that
/// edge, since a bar that shows takes the pointer in that strip.
///
/// CDXC:AppModal 2026-10-14 DECISION:
/// User: "give the scrollbar in Settings margin from the right and make it look just like the one we have in the chat view instead of what we have now." The modal scroll areas along a window's edge (`modal_edge_scrollbar`, the Settings rail) and the chat transcript (`transcript_scrollbar` in native_chat/scrollbar.rs) build their bar here, so they cannot drift apart. The look itself is the hairline of CDXC:DesignSystem 2026-12-05 above.
#[track_caller]
pub(crate) fn app_vertical_scrollbar<H: ScrollbarHandle + Clone>(handle: &H) -> Scrollbar {
    app_scrollbar(Scrollbar::vertical(handle))
}

/// The vertical scrollbar of a scroll area that runs along the modal window's right edge: mount it beside the
/// scroll area (never inside it) and let that area reach the window's edge, keeping a text gutter of at least the
/// bar's strip as padding inside it.
#[track_caller]
pub(crate) fn modal_edge_scrollbar<H: ScrollbarHandle + Clone>(handle: &H) -> Scrollbar {
    app_vertical_scrollbar(handle)
}
