use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::ElementExt as _;
use gpui_component::h_flex;
use gpui_component::tooltip::ManagedTooltipExt as _;
use gpui_component::tooltip::ManagedTooltipPlacement;
use serde_json::json;

use super::appearance::SidebarAppearance;
use crate::app::consts::*;
use crate::app::helpers::*;
use crate::app::render::window_drag_region::window_drag_region;
use crate::*;

/// The narrowest a top-row button gets when the sidebar is too narrow for the full 34pt slots:
/// its 15pt icon plus 2pt either side, so every button stays visible.
///
/// CDXC:Sidebar 2026-10-29 DECISION:
/// User, asked whether Claude's button may stay hidden at the default macOS sidebar width (235pt,
/// 1pt short of fitting Claude, Search and the menu at the old 20pt minimum): "Yes, make it fit".
/// The minimum is 19pt (was 20pt), which only matters while a row is squeezed: at any width where
/// the buttons fit at their full 34pt slots, nothing changed.
pub(crate) const SIDEBAR_TOP_ROW_BUTTON_MIN_WIDTH: f32 = 19.0;

/// A top-row button's full width, its height and its corners, before the zoom: the one button
/// size every row at the top of the sidebar shares (28 high, corner 7).
///
/// CDXC:Sidebar 2026-11-11 DECISION:
/// User (sidebar top page, Q2420 A, Q2421, Q2422, Q2426): keep the four rows at the top of the sidebar but tidy them: one button height and one corner radius for every row (28 high, radius 7), and every row on the same left and right edges (8pt in). Search stays in the top row and Add project moves up beside it, to its right ("i dont like new project shown like button without bg there fam add it to the top row instead please to the right of search"); the bell and the menu stay. When the sidebar is narrow, words give way before controls do. The spacing and the Spaces' height are the ones the user picked on 2026-12-28 (space_tabs.rs).
/// SEE-ALSO: native_sidebar/new_session_row.rs, selectors.rs, machines.rs, bots.rs, unified/header.rs and notification_feed/mod.rs (the bell), which share these sizes.
pub(crate) const SIDEBAR_TOP_ROW_BUTTON_WIDTH: f32 = 30.0;
pub(crate) const SIDEBAR_TOP_ROW_BUTTON_HEIGHT: f32 = 28.0;
pub(crate) const SIDEBAR_TOP_ROW_BUTTON_RADIUS: f32 = 7.0;
/// Where the menu button sits before the sidebar has drawn it (titlebar/menu_panels.rs), down and
/// in from the window's top left corner.
pub(crate) const SIDEBAR_TOP_EDGE_INSET: f32 = 8.0;

/// How far every element of the sidebar keeps from its visible left and right edges, before the
/// zoom: the top row's last button, New session, the Spaces, project headers, the right end of
/// session cards and section labels (which keep their indent under their project on the left), the
/// Unified sidebar's rows, the cards under the list, the workspace switcher and the usage cards.
///
/// CDXC:Sidebar 2026-11-20 DECISION:
/// User: "fix the gap from the right side to match the left side; even best to have 10px on either side, here and for the rest of the sidebar." Docked beside the work area card, everything sat about 8pt from the window's left edge but 14 to 16pt from the card, because the divider's 1pt and the frame's gutter (6pt in all) lie between the sidebar's own right edge and the card, which is the edge the user sees. Every row now takes both insets from `GhostexGpuiApp::native_sidebar_side_insets`: 10pt from the window's (or the floating panel's) left edge and 10pt from the card, the right one giving up that gutter. This supersedes the 8pt edges of the 2026-11-11 decision above and the usage strip's 2026-11-18 right-inset fix (usage.rs), which did the same for the strip alone.
pub(crate) const SIDEBAR_SIDE_INSET: f32 = 10.0;

/// The sidebar's side insets in window points, at the zoom: `left` from the sidebar's left edge,
/// `right` from its own right edge, which is `right_gutter` short of the edge the user sees there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SidebarSideInsets {
    pub(crate) left: f32,
    pub(crate) right: f32,
}

pub(crate) fn sidebar_side_insets(scale: f32, right_gutter: f32) -> SidebarSideInsets {
    SidebarSideInsets {
        left: SIDEBAR_SIDE_INSET * scale,
        right: (SIDEBAR_SIDE_INSET * scale - right_gutter).max(0.0),
    }
}

impl GhostexGpuiApp {
    /// Where the docked sidebar's top row starts, past the lights where the window has them.
    fn docked_top_row_leading(&self, scale: f32) -> f32 {
        let reserved = self.window_controls_reserved();
        #[cfg(not(ghostex_web))]
        let corner_leading_x = if self.window_lights_in_rail() {
            crate::app::helpers::mac_lights_tab_button_x()
        } else {
            crate::app::helpers::sidebar_toggle_leading_x(reserved)
        };
        #[cfg(ghostex_web)]
        let corner_leading_x = crate::app::helpers::sidebar_toggle_leading_x(reserved);
        (corner_leading_x - self.sidebar_rail_width()).max(5.0 * scale)
    }

    /// Whether the docked sidebar's top row can hold Flow's Back and Forward buttons beside its
    /// other buttons at their narrowest, Add project in the menu.
    #[cfg(not(ghostex_web))]
    pub(crate) fn docked_top_row_has_room_for_back_forward(&self) -> bool {
        let snapshot = self.native_sidebar.snapshot.as_ref();
        let Some(snapshot) = snapshot.filter(|_| self.sidebar_laid_out_docked()) else {
            return false;
        };
        let scale = SidebarAppearance::scale_of(&snapshot.hud);
        let others = 1
            + usize::from(self.titlebar_notification_bell_visible())
            + self.native_extension_sidebar_view().modes.len();
        let room = self.sidebar_width
            - self.docked_top_row_leading(scale)
            - self.native_sidebar_side_insets(scale).right
            - (crate::navigation_history::BACK_FORWARD_WIDTH + TOP_ROW_TIGHT_GAP) * scale;
        room >= top_row_narrowest(others, scale)
    }

    /// Whether the docked sidebar's top row can hold Flow's Update button (app/islands/update_sign.rs)
    /// in its free middle, with every other button there at its full size: none of them moves when
    /// it comes.
    #[cfg(not(ghostex_web))]
    pub(crate) fn docked_top_row_has_room_for_update_sign(&self) -> bool {
        let snapshot = self.native_sidebar.snapshot.as_ref();
        let Some(snapshot) = snapshot.filter(|_| self.sidebar_laid_out_docked()) else {
            return false;
        };
        let scale = SidebarAppearance::scale_of(&snapshot.hud);
        let back_forward =
            self.flow_back_forward_on() && self.docked_top_row_has_room_for_back_forward();
        let buttons = 2
            + usize::from(self.titlebar_notification_bell_visible())
            + self.native_extension_sidebar_view().modes.len();
        let mut taken = buttons as f32 * (SIDEBAR_TOP_ROW_BUTTON_WIDTH + TOP_ROW_GAP)
            + crate::app::islands::update_sign::UPDATE_SIGN_WIDTH;
        if back_forward {
            taken += crate::navigation_history::BACK_FORWARD_WIDTH + TOP_ROW_GAP;
        }
        let room = self.sidebar_width
            - self.docked_top_row_leading(scale)
            - self.native_sidebar_side_insets(scale).right;
        room >= taken * scale
    }

    /// What lies between the sidebar's own right edge and the edge the user sees there: docked
    /// beside the work area card, the divider's 1pt and the frame's gutter (6pt in all, not
    /// zoomed: the window's, not the sidebar's); nothing for the floating sidebar, a card of its
    /// own. The web build draws the same frame (apps/gpui-web/src/shell.rs).
    pub(crate) fn native_sidebar_right_gutter(&self) -> f32 {
        if self.sidebar_laid_out_docked() {
            WORK_AREA_FRAME_MARGIN
        } else {
            0.0
        }
    }

    /// The side insets every sidebar row uses (`SIDEBAR_SIDE_INSET`).
    pub(crate) fn native_sidebar_side_insets(&self, scale: f32) -> SidebarSideInsets {
        sidebar_side_insets(scale, self.native_sidebar_right_gutter())
    }

    /// Where a tooltip under a row that fills the sidebar may spread: between the side insets, so
    /// it is as wide as the row's box.
    pub(super) fn native_sidebar_tooltip_span(
        &self,
        scale: f32,
    ) -> super::tooltips::SidebarTooltipSpan {
        super::tooltips::SidebarTooltipSpan::inside(
            self.sidebar_width,
            self.native_sidebar_side_insets(scale),
        )
    }
}
/// The room between the top row's buttons, and the tighter room once they have to narrow.
const TOP_ROW_GAP: f32 = 4.0;
const TOP_ROW_TIGHT_GAP: f32 = 2.0;

/// How the top row's buttons share the room right of Toggle sidebar.
#[derive(Clone, Copy, Debug, PartialEq)]
struct TopRowFit {
    /// Whether Add project stays in the row; it folds into the menu, as its first row, when the
    /// row cannot hold every button at its narrowest (the menu lists it only then:
    /// `native_sidebar_more_menu_now`).
    add_project: bool,
    gap: f32,
    /// The row's right padding, which gives way last, only so the menu never runs past the edge.
    trailing: f32,
}

/// How wide `buttons` of the top row are at their narrowest.
fn top_row_narrowest(buttons: usize, scale: f32) -> f32 {
    let gaps = buttons.saturating_sub(1) as f32 * TOP_ROW_TIGHT_GAP;
    (buttons as f32 * SIDEBAR_TOP_ROW_BUTTON_MIN_WIDTH + gaps) * scale
}

/// `room` is the row's width less its leading padding and Toggle sidebar, `buttons` how many sit
/// right of it counting Add project, `toggle` whether Toggle sidebar is there (its gap counts),
/// `trailing` the right padding the row wants. All in window points, at `scale`.
///
/// CDXC:Sidebar 2026-11-11 WHY:
/// The user skipped the sidebar page's question on the narrowest width (Q2460), so its recommended answer stands: at 190 four buttons cannot fit beside Toggle sidebar, so Add project folds into the menu (its first row) and comes back as soon as all four fit at their narrowest, about 210 wide.
fn top_row_fit(room: f32, buttons: usize, trailing: f32, scale: f32) -> TopRowFit {
    let need = |count: usize, width: f32, gap: f32| {
        (count as f32 * width + count.saturating_sub(1) as f32 * gap) * scale
    };
    if need(buttons, SIDEBAR_TOP_ROW_BUTTON_WIDTH, TOP_ROW_GAP) + trailing <= room {
        return TopRowFit {
            add_project: true,
            gap: TOP_ROW_GAP,
            trailing,
        };
    }
    let narrowest = |count| top_row_narrowest(count, scale);
    if narrowest(buttons) + trailing <= room {
        return TopRowFit {
            add_project: true,
            gap: TOP_ROW_TIGHT_GAP,
            trailing,
        };
    }
    TopRowFit {
        add_project: false,
        gap: TOP_ROW_TIGHT_GAP,
        trailing: trailing.min((room - narrowest(buttons - 1)).max(0.0)),
    }
}

/// The y the window corner's controls centre on, on every OS: the macOS traffic lights'
/// (`traffic_light_position` at 11.5pt, 14pt tall) and the workarea header's toggles.
const WINDOW_CORNER_CENTER_Y: f32 = 18.5;

/// The docked row's top padding at this sidebar zoom, which keeps its buttons on
/// `WINDOW_CORNER_CENTER_Y`. It is the row's usual 5pt at 100% and runs out at a zoom so large the
/// buttons would have to start above the window.
///
/// CDXC:Sidebar 2026-10-31 WHY:
/// GitHub #375: the sidebar zoom shrinks this row, so at 90% a padding that scaled with it put the buttons 1.85pt above the traffic lights and the workarea header's own buttons, whatever their size. The lights and the header do not zoom, so this row holds their centre line instead of scaling away from it.
pub(crate) fn corner_row_top_padding(scale: f32) -> f32 {
    (WINDOW_CORNER_CENTER_Y - TITLEBAR_CONTROL_HEIGHT * scale / 2.0).max(0.0)
}

/// More room under the top row in the window's corner on macOS, unscaled like the lights.
///
/// CDXC:Sidebar 2026-11-21 DECISION:
/// User: on macOS the traffic lights sit too close to the New session button; shift it, and
/// everything under it in the sidebar, 2px down, with the gaps between them unchanged. Windows and
/// Linux keep theirs. The top row's bottom padding grows by 2pt there (the full-height floating
/// panel keeps its even padding), which moves the New session row and the list below it. The rail
/// does not follow: its icons hang from Toggle sidebar's centre (sidebar_rail/render.rs).
const MAC_LIGHTS_ROW_EXTRA_BOTTOM: f32 = if cfg!(all(target_os = "macos", not(ghostex_web))) {
    2.0
} else {
    0.0
};

/// The height of the sidebar's top row in the window's corner (Toggle sidebar's line, the traffic
/// lights' on macOS): its top padding, a titlebar button and its bottom padding.
pub(crate) fn corner_row_height(scale: f32) -> f32 {
    corner_row_top_padding(scale)
        + TITLEBAR_CONTROL_HEIGHT * scale
        + 3.0 * scale
        + MAC_LIGHTS_ROW_EXTRA_BOTTOM
}

/// The floating sidebar's top row's top padding while the panel carries the traffic lights: the
/// docked row's, which centres its buttons on the lights, `gutter` lower (the work area frame's,
/// which moves the lights down too; `floating_sidebar_lights_row`).
fn lights_row_top_padding(scale: f32, gutter: f32) -> f32 {
    corner_row_top_padding(scale) + gutter
}

/// Where the red light's visible edge starts from the floating sidebar's left edge: its button sits
/// at the window's own light position (`workspace_traffic_light_position`; the panel moves in by
/// the frame's gutter, the same as the lights) and AppKit draws the light's rim
/// half a point inside it (measured at 2x). The lights do not scale with the sidebar's zoom.
const FLOATING_ROW_EDGE_INSET: f32 = 11.5;

/// The floating sidebar's top row's right padding, so its last icon ends as far from the panel's
/// right edge as the red light starts from its left: the inset less what lies between a top-row
/// button's edge and the glyph it draws, at this zoom (`FLOATING_ROW_ICON_INSET`).
///
/// Never below 0: from about 123% the room between a button's edge and its glyph alone is wider
/// than the inset, so there the gap is that room (12.2pt at 130%). Running the row past the
/// sidebar's edge instead would cut the menu button's hover fill and click area at the panel's edge.
///
/// CDXC:Sidebar 2026-11-07 WHY:
/// A contributor change from the GitHub #432 follow-up PR, not a maintainer decision (promote it to a DECISION if you agree with it). The traffic lights and the row's icons sit symmetrically in the floating sidebar's top row: the last icon (the menu) ends as far from the panel's right edge as the red light starts from its left, and the lights and icons share one centre line with as much room under them as above (`lights_row_top_padding`), so the lights read as part of the row rather than as something laid over it.
fn floating_row_trailing_padding(scale: f32) -> f32 {
    (FLOATING_ROW_EDGE_INSET - FLOATING_ROW_ICON_INSET * scale).max(0.0)
}

/// From a top-row button's edge to the visible edge of the glyph it shows, at 100%: the button
/// centres a 15pt icon, whose menu glyph shows about 1.85pt inside its box (fitted to the menu
/// icon measured at 2x at 90%, 100% and 110%, within a device pixel).
const FLOATING_ROW_ICON_INSET: f32 = (SIDEBAR_TOP_ROW_BUTTON_WIDTH - 15.0) / 2.0 + 1.85;

impl GhostexGpuiApp {
    /// CDXC:Sidebar 2026-09-19 DECISION:
    /// User: the Search row and the Commands row are each one pixel taller.
    /// Both rows keep those heights now that the hairlines are gone; the pixel each border used to
    /// take out of the border-box went back into the padding, so neither row's content moved.
    /// (The Commands row left on 2026-11-11: CDXC:Sidebar 2026-11-11 DECISION in usage.rs.)
    pub(crate) fn render_native_sidebar_navigation(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let owns_window_corner = self.sidebar_laid_out_docked();
        self.render_native_sidebar_row(appearance, owns_window_corner, cx)
    }

    /// The top row. `owns_window_corner` draws it as the docked sidebar's top row, in the window's
    /// top-left corner: the desktop's Claude header draws that same row while Claude has the
    /// sidebar hidden (app/claude_web/header.rs).
    pub(crate) fn render_native_sidebar_row(
        &self,
        appearance: &SidebarAppearance,
        owns_window_corner: bool,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        /*
        CDXC:Sidebar 2026-09-20 DECISION:
        User: with the titlebar row deleted, the sidebar's Search row is what sits in the window's
        top-left corner, so it reserves the macOS traffic lights and is the window's drag handle
        there. It does so only while the sidebar is docked: the hover-reveal panel renders this same
        row below the workarea header, where there are no lights to clear.
        Superseded in part by CDXC:Titlebar 2026-11-07 DECISION in helpers/work_area_frame.rs: on
        macOS the floating sidebar starts at the window's top and shows the lights at this row's
        start, which it keeps clear (`lights_reserve`), and in full screen no row reserves them.
        CDXC:Sidebar 2026-09-23 DECISION:
        User: on Windows and Linux too, the Toggle sidebar button sits at the top
        left of the sidebar, and dragging the sidebar's top row moves the window. So this row owns
        the corner on every OS; only the traffic-light reserve is macOS's own
        (`SIDEBAR_TOGGLE_LEADING_X`). This supersedes the 2026-09-20 rule that kept the row a plain
        row off macOS, with the toggle in the workarea header.
        CDXC:Sidebar 2026-11-10 DECISION:
        User: "please remove this icon from the top of the sidebar it's confusing" (the chat icon,
        Toggle Agents Panel, that sat right of Toggle sidebar here and in the collapsed header).
        Both draw only Toggle sidebar now; the Agents Panel still folds with Expand side panel
        (Cmd+Ctrl+E, the view tab strip's expand button, the command palette).
        CDXC:Sidebar 2026-09-23 WHY:
        On Windows WM_NCHITTEST reports the Drag region as caption wherever no interactive child
        occludes it, and a caption press never reaches an `on_click`, so every button in this row
        occludes there.
        */
        /*
        CDXC:Sidebar 2026-09-21 DECISION:
        User: the Search and the Commands buttons are icon-only buttons with the icon they already
        show, the label and shortcut in the tooltip ("Search (⌘P)", "Commands (⌘⇧P)"), and the
        buttons of both rows align right, against the sidebar's trailing edge. This supersedes the
        2026-09-20 rule that aligned them left.
        CDXC:Sidebar 2026-10-11 DECISION:
        User: the bottom-left Commands item is always just the lightning icon button, aligned to the
        right of the sidebar's bottom bar with its "Commands (Ctrl+Shift+P)" tooltip, and never
        expands to the "Commands" label when the sidebar is wide. This supersedes the 2026-09-28
        width threshold and its 2026-10-11 441px revision.
        */
        /*
        CDXC:Sidebar 2026-10-11 DECISION:
        User: "i actually want search and notifications to be always shown, there's space for those
        too in all cases" (2026-10-05). Search, the bell and the menu button stay in the top row at
        every sidebar width, and nothing collapses into the sidebar menu any more. Send Bug / Feedback is a
        row of the More options menu (CDXC:Feedback 2026-10-14 in
        packages/gx-core/src/sidebar_menu/navigation.rs). This supersedes the 2026-09-23 rule that
        moved Search and Notifications into the menu together. Add project, which joined this row
        on 2026-11-11, is the one button that gives way on a narrow sidebar: it becomes the
        menu's first row then (`top_row_fit`).
        */
        /*
        CDXC:Sidebar 2026-09-21 DECISION:
        User: the Toggle sidebar button sits left of Search, so it stays in exactly the same spot
        always. While the sidebar is docked this row owns the window's top-left corner, so it draws
        the button (right after the traffic lights on macOS) at the unscaled x the collapsed
        workarea header draws it (`SIDEBAR_TOGGLE_LEADING_X`); the header only draws it while
        collapsed.
        Superseded in part by CDXC:Titlebar 2026-11-07 DECISION in helpers/work_area_frame.rs: on
        macOS the lights hide with the sidebar, so the header
        draws the button at the edge strip's x and it moves left when the sidebar closes; both rows
        still read one value, `sidebar_toggle_leading_x`.
        */
        // Hermes, Search and Toggle sidebar are the rail's (app/sidebar_rail/); the bell stays here.
        // Each sidebar extension with a mode has its button here (extension_panel/).
        let extension_modes = self.native_extension_sidebar_view().modes;
        let bell_visible = self.titlebar_notification_bell_visible();
        let tooltip_delay = appearance.tooltip_delay;
        // The toggle's window x while this row owns the corner: past the traffic lights where the
        // window draws them, at the edge strip's width otherwise (sidebar hidden, full screen).
        // The sidebar starts the rail's width in from the window's edge (the rail sits left of it,
        // app/sidebar_rail/), so the same window x is that much less in this row.
        // CDXC:Sidebar 2026-11-20 DECISION:
        // User (rail, after trying the bell in the corner): "The sidebar collapse button moves from
        // the rail's foot to the top of the sidebar, in the spot the bell has now (top-left of the
        // top bar, after the macOS traffic lights), and the bell moves to the right side of the top
        // bar. Same when the sidebar is hidden (the header's copy)." So with the rail on too, Toggle
        // sidebar holds the corner and the bell sits before the menu. This supersedes
        // the same day's Q4318 B (the bell in the corner, Toggle sidebar at the rail's foot). The
        // bell keeps that place; Toggle sidebar went to the rail's top on 2026-11-21 (below).
        //
        // CDXC:Sidebar 2026-12-07 DECISION:
        // User (window buttons page, Q772 B, Q773 "rail top"): on macOS "the window buttons take the
        // rail's top slot, and Toggle sidebar and the rail icons move one slot down. In full screen
        // it's as today." The lights are back at AppKit's place in the window's corner, over the
        // rail's top slot and reaching into the sidebar, and Toggle sidebar stays the rail's
        // (app/sidebar_rail/render.rs). So this row, docked or floating, draws no toggle: it starts
        // past the lights and right-aligns its buttons after the spacer; with no lights to clear
        // (full screen, Windows, Linux) it starts at the row's own padding. Supersedes the
        // 2026-11-21 decision that moved the lights the rail's width right.
        //
        // CDXC:Titlebar 2026-12-08 DECISION:
        // User (corner buttons page, Q788 "Yes, same gap"): the pinned sidebar's top row started 7pt
        // after the green light on macOS 27, tighter than the 17pt the tab under the lights keeps
        // with the sidebar hidden and floating. With the lights in the rail's top slot the row now
        // starts where the header's and the floating sidebar's do (`mac_lights_tab_button_x`), so
        // its buttons keep the same room from the lights and stay put as the sidebar hides or
        // floats.
        let corner_toggle_x = owns_window_corner.then(|| self.docked_top_row_leading(scale));
        // The floating sidebar's top row while the panel carries the traffic lights at its start
        // (`floating_sidebar_lights_row`). It holds the lights' centre line
        // (`lights_row_top_padding`).
        let lights_row = (!owns_window_corner)
            .then(|| self.floating_sidebar_lights_row())
            .flatten();
        // On macOS the hidden sidebar's top row is the floating panel's, which runs from the
        // window's top with or without the lights (full screen has none): it centres its buttons on
        // the lights' line with as much room under them as above, and keeps the lights' inset on
        // its right (`floating_row_trailing_padding`). A panel under the header, while the window
        // keeps its own lights (`floating_sidebar_full_height`), keeps the plain row.
        let floating_row = !owns_window_corner
            && self.sidebar_layout_collapsed()
            && self.floating_sidebar_full_height();
        // CDXC:Sidebar 2026-11-21 DECISION:
        // User: "When the sidebar is collapsed and floats out on hover, show the sidebar expand
        // (toggle) button at the top of the floating sidebar, right of the macOS traffic lights, so
        // one click docks it." The full-height panel covers the header's own toggle, so its top row
        // draws Toggle sidebar at the window x the docked row gives it (right after the lights the
        // panel carries, at the edge strip's x in full screen), less the panel's own left inset
        // (`floating_reveal_left_inset`, the rail's width included). A panel under the header leaves
        // the header's toggle in view and keeps none. Supersedes the 2026-11-06 row that only kept
        // the lights clear.
        // The row keeps no toggle (the decision above), and the panel, which
        // starts at the rail's edge, shows the window's own lights at their place in the corner,
        // so its buttons start past the lights' tab (`mac_lights_tab_button_x`).
        let floating_toggle_x = floating_row.then(|| {
            (lights_row.map_or(
                crate::app::helpers::sidebar_toggle_leading_x(false),
                |(x, _)| x,
            ) - self.floating_reveal_left_inset())
            .max(5.0 * scale)
        });
        // The row starts at the left with a spacer before its right-aligned buttons.
        let toggle_here = owns_window_corner || floating_toggle_x.is_some();
        let (row_height, top_padding, bottom_padding) =
            if owns_window_corner || lights_row.is_some() || floating_row {
                let top_padding = match lights_row {
                    Some((_, gutter)) => lights_row_top_padding(scale, gutter),
                    None => corner_row_top_padding(scale),
                };
                // A panel that joins the rail from the window's top (a frame gutter above its row,
                // `floating_panel_joins_rail`) keeps the docked row's bottom padding, so its rows
                // sit where the docked sidebar's do.
                let joins_rail = lights_row.is_some_and(|(_, gutter)| gutter > 0.0);
                let bottom_padding = if floating_row && !joins_rail {
                    top_padding
                } else {
                    3.0 * scale + MAC_LIGHTS_ROW_EXTRA_BOTTOM
                };
                (
                    top_padding + TITLEBAR_CONTROL_HEIGHT * scale + bottom_padding,
                    top_padding,
                    bottom_padding,
                )
            } else {
                (35.0 * scale, 5.0 * scale, 3.0 * scale)
            };
        let rows_drop = match owns_window_corner {
            true => self.native_sidebar_rows_drop(row_height),
            false => {
                #[cfg(not(ghostex_web))]
                self.floating_reveal.top_row.set(row_height);
                0.0
            }
        };
        // Flow's Back and Forward start the docked row (app/islands/back_forward.rs).
        #[cfg(not(ghostex_web))]
        let back_forward = (owns_window_corner
            && self.flow_back_forward_on()
            && self.docked_top_row_has_room_for_back_forward())
        .then(|| self.render_back_forward_buttons(scale, cx));
        #[cfg(ghostex_web)]
        let back_forward: Option<AnyElement> = None;
        // Then its Update button, in the free middle (app/islands/update_sign.rs).
        #[cfg(not(ghostex_web))]
        let update_sign = (owns_window_corner
            && self.flow_update_sign_place()
                == Some(crate::app::islands::update_sign::UpdateSignPlace::Sidebar))
        .then(|| {
            use crate::app::titlebar::titlebar_buttons_misc::UpdateButtonPlace;
            let button = self.render_update_button(UpdateButtonPlace::SidebarRow(scale), cx);
            // First in the row it starts where the rows under it do.
            let indent = if back_forward.is_some() { 0.0 } else { 5.0 };
            div()
                .ml(px(indent * scale))
                .child(button)
                .into_any_element()
        });
        #[cfg(ghostex_web)]
        let update_sign: Option<AnyElement> = None;
        #[cfg(not(ghostex_web))]
        let back_forward_width = match &back_forward {
            Some(_) => (crate::navigation_history::BACK_FORWARD_WIDTH + TOP_ROW_TIGHT_GAP) * scale,
            None => 0.0,
        };
        #[cfg(ghostex_web)]
        let back_forward_width = 0.0;
        // The top row's buttons: Add project, the bell, the menu and the sidebar extensions' modes.
        let fit = {
            let width = match f32::from(self.native_sidebar.bounds.size.width) {
                0.0 => self.sidebar_width,
                width => width,
            };
            let leading = corner_toggle_x.or(floating_toggle_x).unwrap_or(5.0 * scale);
            let trailing = if floating_row {
                floating_row_trailing_padding(scale)
            } else {
                self.native_sidebar_side_insets(scale).right
            };
            let buttons = 2 + usize::from(bell_visible) + extension_modes.len();
            top_row_fit(
                width - leading - back_forward_width,
                buttons,
                trailing,
                scale,
            )
        };
        let gap = fit.gap * scale;
        let add_project = fit.add_project;
        h_flex()
            .w_full()
            .h(px(row_height))
            .mt(px(rows_drop))
            .pt(px(top_padding))
            .pb(px(bottom_padding))
            .px(px(5.0 * scale))
            .pr(px(fit.trailing))
            .gap(px(gap))
            /*
            CDXC:Sidebar 2026-10-24 WHY:
            GitHub #288: a right-aligned row that is wider than the sidebar overflows at its start,
            which slid the Toggle sidebar button left by the shortfall and under the macOS green
            window button (about 37pt at a 241pt sidebar with Search, the bell and the menu). The
            corner row therefore starts at the left, its spacer right-aligns the buttons, and the
            buttons right of the spacer narrow to `SIDEBAR_TOP_ROW_BUTTON_MIN_WIDTH` before
            anything overflows, so the toggle keeps its reserved x at every width.
            */
            .when(!toggle_here, |row| row.justify_end())
            .when_some(corner_toggle_x, |row, toggle_x| {
                window_drag_region(row.pl(px(toggle_x)))
            })
            .when_some(floating_toggle_x, |row, toggle_x| row.pl(px(toggle_x)))
            .overflow_hidden()
            /*
            CDXC:Sidebar 2026-09-20 DECISION:
            User: there is no rule under the Search row and none above the usage strip or the
            Commands row. The session list fades out at its bottom end only
            (native_sidebar/scroll_fade.rs) and nothing shades its top, so these rows draw no border
            at all. This supersedes the 2026-09-19 rule that framed the list with a hairline at each
            end.
            */
            .flex_shrink_0()
            .text_color(appearance.chrome_icon)
            /*
            CDXC:Sidebar 2026-09-23 DECISION:
            User: the Toggle sidebar button at the top of the sidebar has the same color as the
            notification bell there, so this row draws its icon in the sidebar's icon grey rather
            than the header's bright one (since 2026-10-29 that grey is the header's own icon colour, see `SidebarAppearance::chrome_icon`).
            */
            .children(back_forward)
            .children(update_sign)
            // The negative margin cancels the row gap this zero-width spacer adds, so the buttons
            // right of it keep their even slots.
            .when(toggle_here, |row| row.child(div().flex_1().mr(px(-gap))))
            .children(extension_modes.iter().map(|button| {
                self.render_native_sidebar_extension_mode_button(button, appearance, cx)
            }))
            // Add project (CDXC:Sidebar 2026-11-11 DECISION at the top of this
            // file); it folds into the menu while the row is too narrow for it (`top_row_fit`).
            .when(add_project, |row| {
                row.child(
                    div()
                        .id("native-sidebar-add-project")
                        .role(gpui::Role::Button)
                        .aria_label(ghostex_i18n::tr("Add project"))
                        .when(cfg!(target_os = "windows"), |button| button.occlude())
                        .h(px(SIDEBAR_TOP_ROW_BUTTON_HEIGHT * scale))
                        .w(px(SIDEBAR_TOP_ROW_BUTTON_WIDTH * scale))
                        .rounded(px(SIDEBAR_TOP_ROW_BUTTON_RADIUS * scale))
                        .flex()
                        .flex_shrink(1.0)
                        .min_w(px(SIDEBAR_TOP_ROW_BUTTON_MIN_WIDTH * scale))
                        .items_center()
                        .justify_center()
                        .cursor_default()
                        .hover(|button| button.bg(appearance.hover))
                        .child(titlebar_svg_icon(
                            "titlebar/folder-plus.svg",
                            15.0 * scale,
                            appearance.chrome_icon,
                        ))
                        .on_click(cx.listener(|app, _, _, cx| {
                            cx.stop_propagation();
                            app.dispatch_native_sidebar_ui(
                                json!({"type": "sidebarAction", "action": "addProject"}),
                                cx,
                            );
                        }))
                        .map(|button| {
                            self.sidebar_focus_stop(
                                button,
                                "navigation:add-project",
                                super::focus_order::SidebarStopPlace::Fixed,
                                appearance,
                                cx,
                            )
                        })
                        .managed_discrete_tooltip_with_placement(
                            ManagedTooltipPlacement::Right,
                            tooltip_delay,
                            move |window, cx| {
                                super::tooltips::sidebar_style_tooltip(
                                    ghostex_i18n::tr("Add project").to_string(),
                                    window,
                                    cx,
                                )
                            },
                        ),
                )
            })
            // CDXC:Notifications 2026-09-20 DECISION:
            // User: the notification bell sits in the sidebar's top row, before the sidebar menu button.
            .when(bell_visible, |row| {
                row.child(self.render_sidebar_notification_bell(appearance, true, cx))
            })
            .map(|row| {
                // The menu as a press on its button opens it: without Add Project while that button
                // is in the row, and without the panels that are switched off
                // (`native_sidebar_more_menu_now`). Read at the press: it copies the whole menu.
                let more_menu = {
                    let view = cx.entity();
                    move |cx: &gpui::App| {
                        let app = view.read(cx);
                        let snapshot = app.native_sidebar.snapshot.as_ref()?;
                        Some(app.native_sidebar_more_menu_now(
                            &snapshot.more_menu,
                            add_project,
                            snapshot.commands_shortcut.as_deref(),
                            cx,
                        ))
                    }
                };
                let more_menu_keyboard = more_menu.clone();
                let more_open = self
                    .native_sidebar
                    .menu
                    .as_ref()
                    .is_some_and(|menu| menu.opened_by(super::menus::SIDEBAR_MORE_TRIGGER));
                row.child(
                    div()
                        .id("native-sidebar-more")
                        .role(gpui::Role::Button)
                        .aria_label("Sidebar menu")
                        .aria_expanded(more_open)
                        .when(cfg!(target_os = "windows"), |button| button.occlude())
                        .h(px(SIDEBAR_TOP_ROW_BUTTON_HEIGHT * scale))
                        .w(px(SIDEBAR_TOP_ROW_BUTTON_WIDTH * scale))
                        .rounded(px(SIDEBAR_TOP_ROW_BUTTON_RADIUS * scale))
                        .flex()
                        .flex_shrink(1.0)
                        .min_w(px(SIDEBAR_TOP_ROW_BUTTON_MIN_WIDTH * scale))
                        .items_center()
                        .justify_center()
                        .cursor_default()
                        .when(more_open, |row| row.bg(appearance.hover))
                        .hover(|row| row.bg(appearance.hover))
                        .child(titlebar_svg_icon(
                            "titlebar/menu-2.svg",
                            15.0 * scale,
                            appearance.chrome_icon,
                        ))
                        .on_prepaint({
                            let bounds = self.native_sidebar.more_button_bounds.clone();
                            move |painted, _, _| bounds.set(Some(painted))
                        })
                        .on_mouse_down(MouseButton::Left, {
                            let bounds = self.native_sidebar.more_button_bounds.clone();
                            move |event: &gpui::MouseDownEvent, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                let Some(items) = more_menu(cx) else {
                                    return;
                                };
                                let trigger = bounds.get().unwrap_or_else(|| gpui::Bounds {
                                    origin: event.position,
                                    size: gpui::size(gpui::px(1.0), gpui::px(1.0)),
                                });
                                Self::toggle_native_sidebar_more_menu(
                                    &items,
                                    trigger,
                                    event.position,
                                    scale,
                                    window,
                                    cx,
                                );
                            }
                        })
                        // The menu opens on the press; Enter and Space reach it as a click.
                        .on_click({
                            let bounds = self.native_sidebar.more_button_bounds.clone();
                            move |event: &gpui::ClickEvent, window, cx| {
                                if !event.is_keyboard() {
                                    return;
                                }
                                cx.stop_propagation();
                                let (Some(trigger), Some(items)) =
                                    (bounds.get(), more_menu_keyboard(cx))
                                else {
                                    return;
                                };
                                Self::toggle_native_sidebar_more_menu(
                                    &items,
                                    trigger,
                                    trigger.center(),
                                    scale,
                                    window,
                                    cx,
                                );
                            }
                        })
                        .map(|button| {
                            self.sidebar_focus_stop(
                                button,
                                "navigation:more",
                                super::focus_order::SidebarStopPlace::Fixed,
                                appearance,
                                cx,
                            )
                        }),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zooming_keeps_the_docked_row_on_the_window_corner_centre_line() {
        for scale in [0.5, 0.8, 0.9, 1.0, 1.1, 1.25] {
            let centre = corner_row_top_padding(scale) + TITLEBAR_CONTROL_HEIGHT * scale / 2.0;
            assert!((centre - WINDOW_CORNER_CENTER_Y).abs() < 0.001, "{scale}");
        }
    }

    #[test]
    fn the_floating_row_centres_on_the_lights_it_carries() {
        // The lights are 14pt tall at AppKit's (11, 11.5) in the panel, which sits one gutter in
        // like them, or one 6pt gutter lower for a row that does not move with them.
        for (gutter, lights_top) in [(0.0, 11.5), (6.0, 17.5)] {
            for scale in [0.9, 1.0, 1.1] {
                let centre =
                    lights_row_top_padding(scale, gutter) + TITLEBAR_CONTROL_HEIGHT * scale / 2.0;
                assert!(
                    (centre - (lights_top + 7.0)).abs() < 0.001,
                    "{gutter} {scale}"
                );
            }
        }
        // At full size and with no gutter the row keeps the floating row's 5pt padding.
        assert_eq!(lights_row_top_padding(1.0, 0.0), 5.0);
    }

    #[test]
    fn the_floating_row_ends_its_last_icon_at_the_lights_inset() {
        for scale in [0.9, 1.0] {
            let gap = floating_row_trailing_padding(scale) + FLOATING_ROW_ICON_INSET * scale;
            assert!((gap - FLOATING_ROW_EDGE_INSET).abs() < 0.001, "{scale}");
        }
        // Larger, the buttons stay inside the sidebar: the gap is their own room.
        for scale in [1.25, 1.3] {
            assert_eq!(floating_row_trailing_padding(scale), 0.0);
        }
    }

    #[test]
    fn the_docked_row_is_unchanged_at_full_size() {
        assert_eq!(corner_row_top_padding(1.0), 5.0);
    }

    #[test]
    fn a_very_large_zoom_keeps_the_docked_row_inside_the_window() {
        assert_eq!(corner_row_top_padding(2.0), 0.0);
    }
}
