//! The work area frame: the work area drawn as one card inside the window, with a gutter all
//! around it and a hairline border, on every desktop platform. The elements that
//! draw it are in `app/element/work_area_frame.rs`.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use gpui::{BoxShadow, Hsla, Pixels, Point, point, px, rgb};

use crate::app::helpers::*;

// CDXC:Titlebar 2026-11-08 DECISION:
// User: "please add setting under this [Frame the work area] to show traffic lights on macos when sidebar is collapsed (default to yes). only show this sub setting on macos". On, the window's traffic lights stayed in its top left with the sidebar collapsed; off, they hid with the sidebar and showed in the floating sidebar's top row. Superseded by the 2026-12-07 decision below, which removed the setting.
//
// CDXC:Titlebar 2026-12-07 DECISION:
// User (window buttons page, Q774 "always in corner"), macOS only, Linux and Windows unchanged: "With the rail on, the window buttons always show in the corner." The rail is the only layout (CDXC:Sidebar 2026-12-07 in packages/gx-core/src/sidebar_rail.rs), so the lights always stay in the window's corner, with the sidebar docked, hidden or floating (`window_controls_state` in floating_reveal/model.rs), on the rail's top row (CDXC:Sidebar 2026-12-07 in app/native_sidebar/navigation.rs); with the sidebar hidden the work area card steps around them and the rail's glass reaches under them as a tab (`work_area_card_notch_overlay` in app/element/work_area_frame.rs), and the floating sidebar and chat run from the window's top past them, showing them through (`floating_panel_joins_rail`). With the rail the only layout, the Show the window buttons when the sidebar is collapsed setting (`showWindowButtonsWhenSidebarCollapsed`) had nothing left to switch and is removed; a value left in a settings file is ignored. Full screen is as before.

/// The rail's colour in the work area card's tab under the macOS lights
/// (`work_area_card_notch_overlay` in app/element/work_area_frame.rs): under glass the rail's extra
/// cover, which over the gutter ring's sidebar tint makes the rail's own tint; on an opaque theme its
/// gradient's top colour, which the rail's gradient barely leaves over the tab's height.
pub(crate) fn work_area_card_notch_tab_color() -> Hsla {
    if window_glass_active() {
        crate::app::sidebar_rail::rail_glass_gutter_tint(sidebar_glass_tint())
    } else {
        sidebar_chrome_gradient_top_color()
    }
}

/// The gutter between the card and the window's edges (and the sidebar), in points.
///
/// CDXC:Workarea 2026-11-20 DECISION:
/// User: "let's remove the mode where we don't frame the main area of the product please. make it framed for everyone and remove the code where it's not framed". The work area is always a card inside the frame, on macOS, Linux and Windows, with the sidebar shown or hidden, windowed and in full screen. The Frame the work area setting (`workAreaFrame`) is gone with its edge-to-edge look; a `workAreaFrame` left in a settings file is ignored. Supersedes the 2026-11-05 opt-in (GitHub issue #407), the 2026-11-08 default for new installs that kept existing files unframed, and the 2026-11-15 per-platform switch.
///
/// CDXC:Workarea 2026-11-05 WHY:
/// The gutter is 6pt on every side, enough to read the card as its own surface without taking room from the work area. The card's radius is the window's corner radius less the gutter (10.5pt), so the two corners run at the same distance, and it stays 10.5pt in full screen, where the window has no corner; what sits inside the card's 1pt border rounds at 9.5pt. The border is the frame's opaque line colour (CDXC:Workarea 2026-12-08 on `work_area_frame_border_color`), and the shadow is light. The card keeps its background and the glass keeps its tints, and the frame stays with the sidebar hidden and in full screen. Linux keeps the same 10.5pt card radius although its windows are usually square (Omarchy's Hyprland rounds them 0) or rounded by the compositor: the card is its own surface inside the window, and one radius keeps the panes and pages that round to it identical on every platform. The work area's web pages are clipped to the card's corners on every platform: a layer mask on macOS, an XShape on each page's X11 window on Linux, a rounded window region on each page's HWND on Windows.
/// SEE-ALSO: app/element/work_area_frame.rs (the card and its glass gutter), app/element/window_corner_pane.rs (panes round to the card), native/macos/GpuiWindowCorners.h, cef/linux_x11.rs and cef/windows.rs (web pages clip to the card).
pub(crate) const WORK_AREA_FRAME_MARGIN: f32 = 6.0;

/// The card's border width, in points.
pub(crate) const WORK_AREA_FRAME_BORDER: f32 = 1.0;

/// The card's corner radius: the window's 16.5pt corner (`MACOS_WINDOW_CORNER_RADIUS`) less the
/// gutter, so the card's corner and the window's run at the same distance.
pub(crate) const WORK_AREA_FRAME_RADIUS: f32 = 16.5 - WORK_AREA_FRAME_MARGIN;

/// The radius of what sits inside the card's border (panes, web pages).
pub(crate) const WORK_AREA_FRAME_INNER_RADIUS: f32 =
    WORK_AREA_FRAME_RADIUS - WORK_AREA_FRAME_BORDER;

/// Whether the window uses the Floating sidebar layout (`windowLayout`).
static FLOATING_SIDEBAR: AtomicBool = AtomicBool::new(false);

/// Reads `windowLayout`: Framed work area (the default) or Floating sidebar.
///
/// CDXC:Workarea 2026-11-25 DECISION:
/// User: "re design the layout the sidebar is floting and the chat is back inverted of current layout", then, told it goes against the 2026-11-20 decision below ("make it framed for everyone"), chose "Floating sidebar as default" with the framed work area kept as an option. Settings > Window & Layout > Layout (`windowLayout`): Floating sidebar (the default until the decision below) draws the sidebar as the card, inset by the gutter with the card's radius and border, and the work area flat behind it, running to the window's right and bottom edges with no border, its panes and web pages square; the gutter around the sidebar and the rail take the work area's colour (under glass and art its tint, `work_area_frame_glass_gutter`). Framed work area is the 2026-11-20 look.
/// CDXC:Workarea 2026-11-25 DECISION:
/// User, when PR 757 was merged: "please let's not change the default for people who install the app newly, i like my current default theme", and existing users keep their current sidebar layout. Framed work area (the 2026-11-20 look) stays the default for everyone; Floating sidebar is a choice in Settings > Window & Layout > Layout.
pub(crate) fn refresh_window_layout(object: &serde_json::Map<String, serde_json::Value>) {
    let layout = object
        .get("windowLayout")
        .and_then(serde_json::Value::as_str)
        .or_else(|| {
            ghostex_settings_catalog::default_value("windowLayout")
                .and_then(ghostex_settings_catalog::J::as_str)
        });
    FLOATING_SIDEBAR.store(layout == Some("floatingSidebar"), Ordering::Relaxed);
}

/// Whether the sidebar is the floating card and the work area flat behind it (`windowLayout`).
pub(crate) fn floating_sidebar_layout() -> bool {
    FLOATING_SIDEBAR.load(Ordering::Relaxed)
}

/// The width the frame's gutter takes from the work area beside the sidebar: a gutter on each side
/// of the card, less the divider's 1pt that counts toward the left one.
pub(crate) const WORK_AREA_FRAME_GUTTER_WIDTH: f32 =
    2.0 * WORK_AREA_FRAME_MARGIN - crate::app::consts::SIDEBAR_DIVIDER_WIDTH;

/// The window frame's one line colour (`FRAME_LINE_DARK_RGB` in app/consts.rs, where the decision
/// is): the work area card's 1pt border, the floating sidebar's edge and border, the rail's divider
/// beside the docked sidebar, and the Linux window's frame.
pub(crate) fn work_area_frame_border_color() -> Hsla {
    use crate::app::consts::{FRAME_LINE_DARK_RGB, FRAME_LINE_LIGHT_RGB};
    rgb(if chrome_uses_light_appearance() {
        FRAME_LINE_LIGHT_RGB
    } else {
        FRAME_LINE_DARK_RGB
    })
    .into()
}

/// The card's shadow: none, so its 1pt border alone draws its edge.
///
/// CDXC:Theming 2026-11-22 DECISION: User: "polishing the ui to be more like clean ... something like t3". The solid window's card drops its shadow (45% black in dark mode, two soft layers in light mode) and keeps only its hairline border, as it already did under glass, where a shadow would darken the wallpaper inside the see-through card.
pub(crate) fn work_area_frame_shadow() -> Vec<BoxShadow> {
    Vec::new()
}

/// The opaque gutter: the sidebar's own chrome gradient, painted by the body row from the window's
/// top edge to its bottom edge exactly as the sidebar paints it, so the gutter reads as sidebar.
pub(crate) fn work_area_frame_gutter_fill() -> gpui::Background {
    sidebar_chrome_fill(false, 180.0)
}

/// Where a workspace window's traffic lights sit: one gutter lower and one gutter further in than
/// AppKit's (11, 11.5), where the body row, the sidebar's top row and the card's header all start
/// one gutter down and the card one gutter in.
///
/// CDXC:Workarea 2026-11-05 WHY:
/// The body row takes the gutter on top too, so the sidebar's top row and the card's header start one gutter lower and the card one gutter in. The lights move by the same gutter, down and in, so they keep the relation to both rows and to the window's edge; left at AppKit's place, they sat 6pt above the buttons beside them.
/// SEE-ALSO: app/workspace_windows/open.rs (the window option).
pub(crate) fn workspace_traffic_light_position() -> Point<Pixels> {
    point(
        px(11.0 + WORK_AREA_FRAME_MARGIN),
        px(11.5 + WORK_AREA_FRAME_MARGIN),
    )
}

/// macOS: where the traffic lights start and end in the window, in points from its left edge: the
/// close button's left and the zoom button's right, as AppKit lays them out
/// (`refresh_window_lights_span` in app/floating_reveal/host_macos.rs reads them on every render of
/// a workspace window). Packed as two f32 bit patterns; 0 until a window has been read.
static MAC_LIGHTS_SPAN: AtomicU64 = AtomicU64::new(0);

/// The lights' span before a window has been read: the close button at
/// `workspace_traffic_light_position`, and three 14pt lights 23pt apart, as macOS 27 draws them.
const MAC_LIGHTS_SPAN_FALLBACK: (f32, f32) = (
    11.0 + WORK_AREA_FRAME_MARGIN,
    11.0 + WORK_AREA_FRAME_MARGIN + 2.0 * 23.0 + 14.0,
);

/// Records where AppKit put the lights (`MAC_LIGHTS_SPAN`).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn set_mac_lights_span(left: f32, right: f32) {
    let packed = (u64::from(left.to_bits()) << 32) | u64::from(right.to_bits());
    MAC_LIGHTS_SPAN.store(packed, Ordering::Relaxed);
}

fn mac_lights_span() -> (f32, f32) {
    match MAC_LIGHTS_SPAN.load(Ordering::Relaxed) {
        0 => MAC_LIGHTS_SPAN_FALLBACK,
        packed => (
            f32::from_bits((packed >> 32) as u32),
            f32::from_bits(packed as u32),
        ),
    }
}

/// macOS: the window x of the right edge of the rail-coloured tab under the lights, which the work
/// area card's corner and the floating panels step around (`window_lights_tab` in
/// app/sidebar_rail/render.rs): as far past the green light as the red light starts from the
/// window's edge.
///
/// CDXC:Titlebar 2026-12-08 DECISION:
/// User, on the tab the work area card's corner takes around the lights with the sidebar hidden (Q775 A): "noy enogh padding on right side of fullscren button". The tab ended at window x 80, 3pt past the green light on macOS 27 (whose lights are 14pt and 23pt apart) against the 17pt the red light keeps from the window's edge. It now leaves the same room right of the green light as left of the red one, read from where AppKit lays the lights out, since their size and spacing change between macOS releases; the header's first button keeps its 4pt from the tab's edge.
pub(crate) fn mac_lights_tab_right() -> f32 {
    let (left, right) = mac_lights_span();
    right + left
}

/// macOS: the window x where a row's first button starts past the tab under the lights, a little air
/// from the tab's edge: the header's bell with the sidebar hidden (render/workarea_header/breadcrumb.rs),
/// in the Framed work area and the Floating sidebar layout alike, the floating sidebar's top row
/// (`floating_sidebar_lights_row`) and the pinned sidebar's (native_sidebar/navigation.rs).
pub(crate) fn mac_lights_tab_button_x() -> f32 {
    mac_lights_tab_right() + 4.0
}

/// The sidebar toggle's window x, whichever row draws it (the docked sidebar's top row or the
/// header while the sidebar is hidden): its x from the frame's outer edge, one gutter further in,
/// where the traffic lights moved in by a gutter too (`workspace_traffic_light_position`).
/// `lights_reserved` is `GhostexGpuiApp::window_controls_reserved`.
///
/// CDXC:Titlebar 2026-11-05 WHY:
/// Both rows read this one value, so the toggle keeps the distance from the green light that the 88pt reserve gives it (CDXC:Titlebar 2026-10-11 DECISION in consts.rs) and does not move when the sidebar opens or closes (CDXC:Titlebar 2026-09-20; on macOS see the 2026-11-07 decision below); the row's fit check (`sidebar_top_row_fits`) reads it as well, so a narrow sidebar drops buttons before its menu slides off the edge.
///
/// CDXC:Titlebar 2026-11-07 DECISION:
/// User: "seems very minor but sure do it why not" (GitHub #432), then "OK after your notes are addressed" when approving PR #455 on 2026-11-07. On macOS the window's traffic lights hide with the sidebar and show in the floating sidebar's top row instead (`floating_reveal_carries_window_controls`), so with the lights gone the toggle takes the x it has on Windows and Linux, the edge strip's width (16pt with the frame's gutter). In full screen the header's left group starts there too, and neither the docked nor the floating sidebar's top row keeps room for the lights, because macOS draws them only in the title bar that slides down on hover (`window_controls_reserved`). This supersedes, on macOS, the 2026-11-05 rule that the toggle does not move when the sidebar closes; only the docked sidebar outside full screen keeps the 88pt reserve.
pub(crate) fn sidebar_toggle_leading_x(lights_reserved: bool) -> f32 {
    sidebar_toggle_edge_x(lights_reserved) + WORK_AREA_FRAME_MARGIN
}

/// The sidebar toggle's x from the edge of what holds it, before the frame's gutter: the lights'
/// reserve, or the edge strip's width. The floating sidebar, which sits one gutter in itself, places
/// its row from here.
pub(crate) fn sidebar_toggle_edge_x(lights_reserved: bool) -> f32 {
    if lights_reserved {
        crate::app::consts::SIDEBAR_TOGGLE_LEADING_X
    } else {
        crate::app::floating_reveal::model::FLOATING_REVEAL_EDGE_WIDTH
    }
}

/// The narrowest the sidebar may be: `SIDEBAR_MIN_WIDTH` and one gutter. Dragging the divider, the
/// double-click reset, the width restored at start and the clamp on every frame all read it.
///
/// CDXC:Sidebar 2026-11-05 WHY:
/// With the frame the top row's reserve is 94pt (`sidebar_toggle_leading_x`), 6pt more than without it, and at 190pt with the sidebar zoomed to 90% the card cut the bell in half. Search, the bell and the menu stay in the top row at every width (CDXC:Sidebar 2026-10-11 DECISION in native_sidebar/navigation.rs), so the minimum grows by the same gutter, to 196pt.
pub(crate) fn sidebar_min_width() -> f32 {
    crate::app::consts::SIDEBAR_MIN_WIDTH + WORK_AREA_FRAME_MARGIN
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hidden_sidebar_toggle_sits_on_the_edge_strip() {
        // With no lights to clear the toggle sits where it does on Windows and Linux: the 10pt
        // edge strip, one gutter further in.
        assert_eq!(sidebar_toggle_edge_x(false), 10.0);
        assert_eq!(sidebar_toggle_leading_x(false), 16.0);
    }

    #[test]
    fn the_docked_sidebar_toggle_clears_the_lights() {
        let reserve = crate::app::consts::SIDEBAR_TOGGLE_LEADING_X;
        assert_eq!(sidebar_toggle_edge_x(true), reserve);
        assert_eq!(
            sidebar_toggle_leading_x(true),
            reserve + WORK_AREA_FRAME_MARGIN
        );
        #[cfg(target_os = "macos")]
        assert_eq!(reserve, 78.0);
        #[cfg(not(target_os = "macos"))]
        assert_eq!(reserve, 10.0);
    }
}
