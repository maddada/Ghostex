//! The AppKit host: the panel is a real child window of the main window, and AppKit runs the slide
//! and the pointer-leave dismissal inside `native/macos/GpuiSidebarReveal.m`.

use std::ffi::c_void;

use gpui::Pixels;
use gpui::Point;

use super::model::*;
use crate::app::core::*;
#[cfg(any(target_os = "linux", target_os = "windows"))]
use crate::app::element::window_corner_pane::*;
#[cfg(any(target_os = "linux", target_os = "windows"))]
use crate::app::helpers::work_area_frame::*;
#[cfg(any(target_os = "linux", target_os = "windows"))]
use crate::prelude::*;

unsafe extern "C" {
    fn GhostexGpuiNativeSidebarRevealRequest(
        root: *mut c_void,
        width: f64,
        titlebar_height: f64,
        left_inset: f64,
        edge_hovered: bool,
        requested: bool,
        keep_under_pointer: bool,
    ) -> i32;
    fn GhostexGpuiNativeSidebarRevealUpdate(
        root: *mut c_void,
        popup: *mut c_void,
        enabled: bool,
        width: f64,
        titlebar_height: f64,
        left_inset: f64,
        bottom_inset: f64,
        requested: bool,
        sticky: bool,
        slide_seconds: f64,
        window_controls: bool,
        radii: *const f64,
        lights_tab: *const f64,
        closed_width: f64,
        opens_from_left: bool,
        hold: bool,
    ) -> bool;
    fn GhostexGpuiNativeSidebarRevealSetDismissed(popup: *mut c_void, dismissed: bool);
    fn GhostexGpuiRevealPointerX(root: *mut c_void, x: *mut f64) -> bool;
    fn GhostexGpuiNativeSidebarRevealLeaving(popup: *mut c_void) -> bool;
    fn GhostexGpuiRevealEdgeSync(root: *mut c_void, visible: bool, x: f64, width: f64);
    fn GhostexGpuiRevealEdgeTake(root: *mut c_void, y_fraction: *mut f64) -> i32;
    fn GhostexGpuiSetWindowControlsHidden(root: *mut c_void, hidden: bool);
    fn GhostexGpuiWindowLightsSpan(root: *mut c_void, left: *mut f64, right: *mut f64) -> bool;
}

/// What the native panel needs for its corners: whether it shows the main window's own traffic
/// lights in its top-left (native/macos/GpuiSidebarReveal.m finds them on the window), its
/// corner radii (`floating_panel_corner_radii`), and the step its top-left corner takes around the
/// lights (`floating_reveal_lights_tab`) as width, height and inner radius, then how much of its
/// top edge right of the step it leaves out for the window's own edge line
/// (`FLOATING_PANEL_WINDOW_EDGE_LINE`), all 0 for none.
struct NativeWindowControls {
    shown: bool,
    radii: [f64; 4],
    lights_tab: [f64; 4],
}

/// The window's top edge line that macOS draws on the main window, which a panel joined to the
/// rail would cover from the step to its right edge: the panel leaves this much of its top out
/// there, so the line runs on across the top (CDXC:Titlebar 2026-12-08 DECISION in
/// `layoutCornerMask`, native/macos/GpuiSidebarReveal.m). One point holds the whole line at 1x
/// and 2x; what shows under it is the frame's top gutter, as it does over the work area.
const FLOATING_PANEL_WINDOW_EDGE_LINE: f32 = 1.0;

/// The floating panel's corner radii: top-left, top-right, bottom-right, bottom-left. The
/// full-height panel is a card inside the work area frame, rounded like the work area's card,
/// concentric with the window's corner. A panel under the header takes the window's radius on a
/// corner that sits on the window's own rounded corner, so it never shows past the window's edge,
/// and is square there in full screen, where the screen's corner is; every other corner keeps the
/// floating panels' radius.
///
/// CDXC:Sidebar 2026-11-07 WHY:
/// The native host masks the panel with these four radii and GPUI draws its background square (window.rs): GPUI rounds all four corners alike and the mask can only cut more, so a corner smaller than the panel's 12pt (the card's 10.5pt, a square screen corner) could not be drawn otherwise. Supersedes the 2026-11-06 note that kept the window's 16.5pt corner: the panel now sits inside the frame (CDXC:Sidebar 2026-11-07 WHY on `floating_reveal_full_height` in floating_reveal/model.rs).
fn floating_panel_corner_radii(
    full_height: bool,
    at_window_left: bool,
    fullscreen: bool,
) -> [f32; 4] {
    let panel = FLOATING_PANEL_CORNER_RADIUS;
    if full_height {
        return [crate::app::helpers::WORK_AREA_FRAME_RADIUS; 4];
    }
    let window_corner = if fullscreen {
        0.0
    } else {
        crate::app::element::MACOS_WINDOW_CORNER_RADIUS
    };
    // The panel always runs down to the window's floor.
    let bottom_left = if at_window_left { window_corner } else { panel };
    [panel, panel, panel, bottom_left]
}

impl GhostexGpuiApp {
    /// Hides the main window's own traffic lights while the sidebar is hidden
    /// (`window_controls_shown`); an open floating sidebar shows them again in its top-left. Called on every render of the main window: AppKit can rebuild the
    /// standard buttons (full screen does), so the state is applied again rather than remembered;
    /// the native side only writes when it differs.
    pub(crate) fn sync_window_controls_visibility(&self) {
        unsafe {
            GhostexGpuiSetWindowControlsHidden(self.parent_ns_view, !self.window_controls_shown())
        };
    }

    /// Reads where AppKit put this window's traffic lights, for the tab under them
    /// (`mac_lights_tab_right`). Called at the start of every render of the main window, before
    /// anything lays out from it.
    pub(crate) fn refresh_window_lights_span(&self) {
        let (mut left, mut right) = (0.0, 0.0);
        if unsafe { GhostexGpuiWindowLightsSpan(self.parent_ns_view, &mut left, &mut right) } {
            let ours = crate::app::app_zoom::from_system_points;
            crate::app::helpers::set_mac_lights_span(ours(left), ours(right));
        }
    }

    fn native_window_controls(&self, content: FloatingRevealContent) -> NativeWindowControls {
        // Joined to the rail, the panel is square like the docked sidebar: it sits on no corner
        // of the window and on no card.
        let radii = if self.floating_panel_joins_rail(content) {
            [0.0; 4]
        } else if content.rail {
            // The window's own left side.
            let corner = match self.main_window_fullscreen {
                true => 0.0,
                false => crate::app::element::MACOS_WINDOW_CORNER_RADIUS,
            };
            [corner, 0.0, 0.0, corner]
        } else {
            floating_panel_corner_radii(
                self.floating_reveal_full_height(content),
                self.floating_reveal_left_inset() <= 0.0,
                self.main_window_fullscreen,
            )
        };
        // Joined to the rail, the panel steps around the main window's tab under the lights, which
        // keeps the rail's colour (CDXC:Titlebar 2026-12-08 DECISION on `floating_reveal_lights_tab`),
        // and right of it leaves the window's top edge line showing.
        let lights_tab = self
            .floating_reveal_lights_tab(content)
            .map_or([0.0; 4], |tab| {
                [
                    tab.width,
                    tab.height,
                    tab.radius(),
                    FLOATING_PANEL_WINDOW_EDGE_LINE,
                ]
                .map(crate::app::app_zoom::system_points)
            });
        NativeWindowControls {
            shown: self.floating_reveal_carries_window_controls(content),
            radii: radii.map(crate::app::app_zoom::system_points),
            lights_tab,
        }
    }

    /// Keeps the native hot zone over the window's left edge while the sidebar is collapsed and
    /// hands what the pointer did there since the last sweep to the same arm and disarm the GPUI zone
    /// calls on the other platforms.
    pub(super) fn sync_floating_reveal_native_edge(&mut self) {
        let visible = self.floating_reveal_edge_strip_visible();
        unsafe {
            GhostexGpuiRevealEdgeSync(
                self.parent_ns_view,
                visible,
                crate::app::app_zoom::system_points(self.floating_reveal_edge_x()),
                crate::app::app_zoom::system_points(FLOATING_REVEAL_EDGE_WIDTH),
            )
        };
        if !visible {
            return;
        }
        let mut y_fraction = 0.0;
        match unsafe { GhostexGpuiRevealEdgeTake(self.parent_ns_view, &mut y_fraction) } {
            1 => {
                let want = self.floating_reveal_edge_want(y_fraction < 0.5);
                self.arm_floating_reveal_from_strip(want);
            }
            2 => self.disarm_floating_reveal_edge(),
            _ => {}
        }
    }

    pub(super) fn sync_floating_reveal_host(
        &mut self,
        requested: bool,
        keep_under_pointer: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.floating_reveal.panel.is_some() {
            self.cover_docked_sidebar_once_out(cx);
        }
        let held_by_card = self.floating_rail_out() && self.sidebar_rail_card_open();
        if let Some(panel) = self.floating_reveal.panel.as_ref() {
            let controls = self.native_window_controls(panel.content);
            let closed_width = self.floating_reveal_closed_width();
            let opens_from_left = self.floating_reveal_opens_from_left();
            let hold = self.floating_reveal_held_by_rail();
            unsafe {
                GhostexGpuiNativeSidebarRevealSetDismissed(
                    panel.native_view,
                    self.floating_reveal.leaving,
                )
            };
            let visible = unsafe {
                GhostexGpuiNativeSidebarRevealUpdate(
                    self.parent_ns_view,
                    panel.native_view,
                    true,
                    crate::app::app_zoom::system_points(panel.width),
                    crate::app::app_zoom::system_points(self.floating_reveal_top(panel.content)),
                    crate::app::app_zoom::system_points(self.floating_reveal_left_inset()),
                    crate::app::app_zoom::system_points(
                        self.floating_reveal_card_inset(panel.content),
                    ),
                    requested || self.floating_reveal.pinning,
                    false,
                    floating_reveal_slide_duration(cx.reduce_motion()).as_secs_f64(),
                    controls.shown,
                    controls.radii.as_ptr(),
                    controls.lights_tab.as_ptr(),
                    crate::app::app_zoom::system_points(closed_width),
                    opens_from_left,
                    hold || held_by_card,
                )
            };
            if !visible {
                self.close_floating_reveal(cx);
            } else if unsafe { GhostexGpuiNativeSidebarRevealLeaving(panel.native_view) } {
                if std::mem::take(&mut self.floating_reveal.docked_covered) {
                    cx.notify();
                }
                self.dismiss_floating_reveal_chat_windows(cx);
            }
            return;
        }
        let content = self.floating_reveal_content();
        let width = self.floating_reveal_width_for(content);
        let request = unsafe {
            GhostexGpuiNativeSidebarRevealRequest(
                self.parent_ns_view,
                crate::app::app_zoom::system_points(width),
                crate::app::app_zoom::system_points(self.floating_reveal_top(content)),
                crate::app::app_zoom::system_points(self.floating_reveal_left_inset()),
                self.floating_reveal.edge_hovered && self.floating_reveal_edge_rested(),
                requested,
                keep_under_pointer,
            )
        };
        if request == 1 {
            self.open_floating_reveal(keep_under_pointer, cx);
        }
    }

    pub(super) fn attach_floating_reveal_panel(
        &mut self,
        window: gpui::WindowHandle<gpui_component::Root>,
        native_view: Option<*mut c_void>,
        anchor: Point<Pixels>,
        content: FloatingRevealContent,
        width: f32,
        sticky: bool,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(native_view) = native_view else {
            let _ = window.update(cx, |_, window, _| window.remove_window());
            return false;
        };
        let requested = self.floating_reveal.requested_until.is_some();
        self.floating_reveal.panel = Some(FloatingRevealPanel {
            window,
            native_view,
            anchor,
            content,
            width,
        });
        // A links card opened from the docked sidebar does not stay up over the floating one.
        if content.sidebar {
            self.close_session_links_card(cx);
        }
        let controls = self.native_window_controls(content);
        let visible = unsafe {
            GhostexGpuiNativeSidebarRevealUpdate(
                self.parent_ns_view,
                native_view,
                true,
                crate::app::app_zoom::system_points(width),
                crate::app::app_zoom::system_points(self.floating_reveal_top(content)),
                crate::app::app_zoom::system_points(self.floating_reveal_left_inset()),
                crate::app::app_zoom::system_points(self.floating_reveal_card_inset(content)),
                requested,
                sticky,
                floating_reveal_slide_duration(cx.reduce_motion()).as_secs_f64(),
                controls.shown,
                controls.radii.as_ptr(),
                controls.lights_tab.as_ptr(),
                crate::app::app_zoom::system_points(self.floating_reveal_closed_width()),
                self.floating_reveal_opens_from_left(),
                false,
            )
        };
        if !visible {
            self.close_floating_reveal(cx);
            return false;
        }
        // AppKit sized the panel from the frame it computed just now, from inside this update;
        // GPUI has to be told about that size the same way it is told about every other one.
        self.schedule_floating_reveal_bounds_refresh(cx);
        true
    }

    /// A floating rail stays for its own menus and opened icons.
    fn floating_reveal_held_by_rail(&self) -> bool {
        self.floating_rail_out() && self.sidebar_rail_holds_reveal()
    }

    /// The slide runs in AppKit, so the panel counts as out once its time is over.
    fn cover_docked_sidebar_once_out(&mut self, cx: &mut gpui::Context<Self>) {
        let now = std::time::Instant::now();
        let since = *self.floating_reveal.out_since.get_or_insert(now);
        // The spring takes about twice the slide's name to come to rest.
        let slide = floating_reveal_slide_duration(cx.reduce_motion()) * 2;
        let leaving = self
            .floating_reveal
            .panel
            .as_ref()
            .is_some_and(|panel| unsafe {
                GhostexGpuiNativeSidebarRevealLeaving(panel.native_view)
            });
        if leaving {
            self.floating_reveal.out_since = Some(now);
        } else if now.duration_since(since) >= slide {
            self.cover_docked_sidebar(cx);
        }
    }

    /// The pointer over this window, or `None` off it. Read from AppKit: GPUI hears nothing of a
    /// pointer over a web page.
    pub(super) fn pointer_x_in_window(&self, _window: &gpui::Window) -> Option<f32> {
        let mut x = 0.0;
        unsafe { GhostexGpuiRevealPointerX(self.parent_ns_view, &mut x) }
            .then(|| crate::app::app_zoom::from_system_points(x))
    }

    pub(super) fn dispose_floating_reveal_host(&self, panel: &FloatingRevealPanel) {
        unsafe {
            GhostexGpuiNativeSidebarRevealUpdate(
                std::ptr::null_mut(),
                panel.native_view,
                false,
                0.0,
                0.0,
                0.0,
                0.0,
                false,
                false,
                0.0,
                false,
                std::ptr::null(),
                std::ptr::null(),
                0.0,
                false,
                false,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_corners_follow_the_window_or_the_frame() {
        let window = crate::app::element::MACOS_WINDOW_CORNER_RADIUS;
        let panel = FLOATING_PANEL_CORNER_RADIUS;
        let card = crate::app::helpers::WORK_AREA_FRAME_RADIUS;
        // (full height, at the window's left, full screen)
        // The hidden sidebar is a card inside the frame, windowed and in full screen alike.
        for at_window_left in [false, true] {
            for fullscreen in [false, true] {
                assert_eq!(
                    floating_panel_corner_radii(true, at_window_left, fullscreen),
                    [card; 4]
                );
            }
        }
        // The sessions column alone, under the header at the window's left edge.
        assert_eq!(
            floating_panel_corner_radii(false, true, false),
            [panel, panel, panel, window]
        );
        // In full screen the screen's corner is square.
        assert_eq!(
            floating_panel_corner_radii(false, true, true),
            [panel, panel, panel, 0.0]
        );
        // Beside a docked sidebar it touches no window corner.
        assert_eq!(floating_panel_corner_radii(false, false, false), [panel; 4]);
    }
}
