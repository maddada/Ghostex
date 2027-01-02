//! What floats, how wide it is, and the state the reveal keeps between polls.

use std::time::Instant;

use crate::app::consts::*;
use crate::*;

/// The width of the left-edge strip that arms the reveal, and the only width the workarea gives up
/// for it: the strip is a real sibling frame in the body row, not a layer over the view.
///
/// CDXC:Sidebar 2026-09-20 WHY:
/// Ten pixels because the user picked that number on 2026-09-09 ("narrow the reveal region from
/// 30px to 10px at the sidebar edge to avoid triggering it too easily") and this is the same
/// gesture with the same job. Screen 10 draws the strip six pixels wide, but it draws it tinted so
/// a reader can see it at all, which is a drawing aid rather than a measurement; a real user
/// decision about this exact width outranks it, and keeping the number means the gesture feels on
/// macOS exactly as it does today.
pub(crate) const FLOATING_REVEAL_EDGE_WIDTH: f32 = 10.0;

/// The gap between the window's left border and a panel floated against it.
pub(crate) const FLOATING_REVEAL_LEFT_GAP: f32 = 5.0;

/// The visual line between the floating sidebar and the floating sessions column. It is painted
/// chrome with no id and no listener, so it has no hitbox: the floating panel is not a place to
/// resize the split.
pub(crate) const FLOATING_REVEAL_RAIL_WIDTH: f32 = 2.0;

/// CDXC:Sidebar 2026-09-21 DECISION:
/// User: the floating sessions column always has a set width. It is this constant, clamped to the
/// window, rather than the docked split's share of the window, which grew past 1000px on a wide
/// display.
pub(crate) const FLOATING_REVEAL_AGENTS_COLUMN_WIDTH: f32 = 520.0;

/// The corner radius of the floating panels: the sessions panel here and the Docs view's floating
/// files list (`native/macos/GpuiDocsDrawer.m` cuts the corners, see its CDXC:Sidebar decision).
pub(crate) const FLOATING_PANEL_CORNER_RADIUS: f32 = 12.0;

/// How long a reveal asked for by name (Reveal Active Session) waits for the pointer.
pub(crate) const FLOATING_REVEAL_REQUEST_GRACE_SECS: u64 = 5;

/// How long the panel takes to slide in, and to slide away again.
///
/// CDXC:Sidebar 2026-09-23 DECISION:
/// User: "please also make the animation when the sidebar/chat is hidden and i hover over the left side better", after asking that every panel animation respect the system "reduce animations" setting and follow the Panel animations setting ("none slow normal fast"). The floating panel now slides on the Panel animations duration and curve the docked panels use (`panelAnimationSpeed`, CSS `ease-out`), and macOS Reduce Motion snaps it. This supersedes the 2026-09-22 rule that the slide followed the Collapse animation speed setting and ignored Reduce Motion.
pub(crate) fn floating_reveal_slide_duration(reduce_motion: bool) -> std::time::Duration {
    if reduce_motion {
        return std::time::Duration::ZERO;
    }
    crate::app::panel_motion::panel_motion_duration()
}

/// The reveal's sweep while nothing is on screen: often enough to feel immediate on the edge,
/// rare enough to cost nothing.
pub(crate) const SIDEBAR_HOVER_REVEAL_IDLE_POLL: std::time::Duration =
    std::time::Duration::from_millis(60);

/// The sweep while a panel is out. AppKit runs the slide on its own 120Hz timer and only needs the
/// same 60ms; Windows and Linux step the slide from the sweep itself, so it runs at frame rate.
pub(crate) const SIDEBAR_HOVER_REVEAL_ACTIVE_POLL: std::time::Duration =
    if cfg!(target_os = "macos") {
        std::time::Duration::from_millis(60)
    } else {
        std::time::Duration::from_millis(16)
    };

/// Which panels the floating window carries this time.
///
/// CDXC:Sidebar 2026-09-21 DECISION:
/// User (screen 10, revised 2026-09-21): hovering the left edge floats back what is folded away
/// and it slides away when the pointer leaves. With the sidebar and the sessions column both
/// folded, the top half of the edge floats the sidebar and the bottom half floats the sessions
/// column; with only the sidebar folded the whole edge floats it. With the sidebar docked, its
/// own left 10px floats the folded sessions column beside it. This supersedes the 2026-09-20 rule
/// that one panel always carried the sidebar and that the reveal needed a collapsed sidebar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FloatingRevealContent {
    pub(crate) sidebar: bool,
    pub(crate) agents_column: bool,
    /// The hidden rail, left of the sidebar: it always comes with it
    /// (sidebar_rail/pinned_open.rs). Never asked for on its own.
    pub(crate) rail: bool,
}

/// The open panel: its window, and what it was opened to show.
pub(crate) struct FloatingRevealPanel {
    pub(crate) window: gpui::WindowHandle<gpui_component::Root>,
    #[cfg(target_os = "macos")]
    pub(crate) native_view: *mut std::ffi::c_void,
    /// The panel's top-left in screen coordinates when it opened. GPUI can resize a window on every
    /// backend but can only move one on AppKit, so the other two close the panel rather than leave
    /// it behind when the main window is dragged somewhere else.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub(crate) anchor: gpui::Point<gpui::Pixels>,
    pub(crate) content: FloatingRevealContent,
    pub(crate) width: f32,
}

/// What the panel with the rail keeps right of its sidebar: the work area frame's gutter and the
/// card's line, as the docked sidebar has them.
pub(crate) const FLOATING_RAIL_PANEL_EDGE: f32 =
    crate::app::helpers::WORK_AREA_FRAME_MARGIN + crate::app::helpers::WORK_AREA_FRAME_BORDER;

/// How long the pointer rests on the window's edge before the rail comes: rows and menus of the
/// sidebar start close to it.
pub(crate) const RAIL_EDGE_REST: std::time::Duration = std::time::Duration::from_millis(90);

/// How long the main window's focus may take to come back once the panel's window has closed.
pub(crate) const FLOATING_REVEAL_FOCUS_RETURNS: std::time::Duration =
    std::time::Duration::from_millis(400);

/// The slide, on the two backends that have to run it themselves.
///
/// CDXC:Sidebar 2026-09-20 WHY:
/// AppKit animates the panel by resizing the child window while the content inside stays
/// right-aligned at full width, so the page slides in without reflowing. Windows and Linux have the
/// same shape available (`Window::resize` is the one cross-platform geometry call GPUI exposes) and
/// none of the alternatives: a full-width window sliding its content would leave a transparent
/// interactive region over the workarea, which is exactly the overlay the layout rules forbid.
#[cfg(not(target_os = "macos"))]
#[derive(Clone, Copy, Debug)]
pub(crate) struct FloatingRevealSlide {
    pub(crate) spring: ghostex_islands_core::spring::Spring,
    pub(crate) stepped: Instant,
}

#[cfg(not(target_os = "macos"))]
impl Default for FloatingRevealSlide {
    fn default() -> Self {
        Self {
            spring: ghostex_islands_core::spring::Spring::unit(
                0.0,
                crate::app::panel_motion::panel_spring(),
            ),
            stepped: Instant::now(),
        }
    }
}

#[derive(Default)]
pub(crate) struct FloatingRevealState {
    pub(crate) panel: Option<FloatingRevealPanel>,
    /// The left-edge strip has the pointer. Set by the strip's own mouse-move, cleared when the
    /// pointer leaves it and whenever the panel closes, so a panel the pointer walked away from
    /// cannot re-open under a stale hover.
    pub(crate) edge_hovered: bool,
    /// A reveal asked for by name holds the panel open until the pointer visits it or this passes.
    pub(crate) requested_until: Option<Instant>,
    /// What the gesture that armed or requested the reveal asked for. Cleared when the panel
    /// closes.
    pub(crate) want: FloatingRevealContent,
    /// The floating sidebar was pinned and stands over the docked one until that is drawn
    /// (pin.rs).
    pub(crate) pinning: bool,
    /// How high the floating sidebar's top row was drawn last.
    pub(crate) top_row: std::cell::Cell<f32>,
    /// The last sweep of a pin found the docked sidebar drawn at rest.
    pub(crate) docked_drawn: bool,
    /// The sidebar was closed while it was being pinned: the panel slides away wherever the
    /// pointer is.
    pub(crate) leaving: bool,
    /// The rail was pinned in the panel, which keeps showing it while the window's own comes in
    /// under it (sidebar_rail/pinned_open.rs).
    pub(crate) rail_staying: bool,
    /// The docked sidebar is whole under the panel that shows the same one, and draws nothing.
    pub(crate) docked_covered: bool,
    /// When the edge got the pointer, which has to rest there a moment before the rail comes.
    pub(crate) edge_since: Option<Instant>,
    /// When the panel came out.
    #[cfg(target_os = "macos")]
    pub(crate) out_since: Option<Instant>,
    /// The sidebar was closed, and nothing floats it back until the pointer has left its place.
    pub(crate) held: Option<super::pin::RevealHeld>,
    /// When the panel's window was last taken away.
    pub(crate) closed_at: Option<Instant>,
    /// The docked sidebar has the pointer, which keeps a panel open beside it.
    #[cfg(not(target_os = "macos"))]
    pub(crate) sidebar_hovered: bool,
    /// When the pointer left the panel, for the dismissal delay.
    #[cfg(not(target_os = "macos"))]
    pub(crate) outside_since: Option<Instant>,
    /// The panel, its workspace window or one of its chat's windows has been active since the
    /// panel opened, so focus leaving all of them now is the user going elsewhere.
    #[cfg(not(target_os = "macos"))]
    pub(crate) focus_held: bool,
    #[cfg(not(target_os = "macos"))]
    pub(crate) slide: FloatingRevealSlide,
}

/// macOS: (whether the window shows its own traffic lights, whether its top-left keeps room for
/// them). Always shown, with the sidebar docked, hidden or floating, in the rail's top slot
/// (CDXC:Titlebar 2026-12-07 DECISION in helpers/work_area_frame.rs), and in full screen, where
/// macOS needs them for the title bar that slides down over the window; room is kept only outside
/// full screen (CDXC:Titlebar 2026-11-07 DECISION in helpers/work_area_frame.rs).
fn window_controls_state(fullscreen: bool) -> (bool, bool) {
    let shown = cfg!(target_os = "macos");
    (shown, shown && !fullscreen)
}

impl GhostexGpuiApp {
    /// Whether the window may be inactive only because the panel's own window just went.
    ///
    /// CDXC:Sidebar 2026-12-29 WHY:
    /// On Linux the main window loses the focus twice within a few milliseconds when the panel's window closes (X11 reports the pointer's window as focused in between), so the first return must not end the wait. A press on the rail while the sidebar floats closes the panel and opens a menu, and that moment closed the menu again: the rail's right-click menus needed a second click. Nothing tells that moment from the user leaving for another app, so menus stay at first and `close_menus_unless_focus_returns` (workspace_windows/open.rs) looks once more and closes them if the focus stayed away.
    pub(crate) fn floating_reveal_took_focus_along(&self) -> bool {
        cfg!(target_os = "linux")
            && self
                .floating_reveal
                .closed_at
                .is_some_and(|at| at.elapsed() < FLOATING_REVEAL_FOCUS_RETURNS)
    }

    /// The reveal exists while something is folded away: the collapsed sidebar, or the sessions
    /// column an expanded view has taken the workarea from.
    pub(crate) fn floating_reveal_eligible(&self) -> bool {
        let content = self.floating_reveal_available();
        content.sidebar || content.agents_column
    }

    /// CDXC:Sidebar 2026-09-21 DECISION:
    /// User: with the sidebar shown, the floating sessions pane always opens to the right of the
    /// sidebar, whether a hover on the sidebar's left edge or a session click asked for it. This
    /// supersedes the same-day arrangement that floated it over the sidebar for the hover.
    ///
    /// CDXC:Sidebar 2026-11-11 DECISION:
    /// User: "shift the floating left sidebar a bit to the right (by 5px) so it's not directly on the edge. do this for chat and sidebar actually when shown as overlay on the left border itself". A panel floated at the window's left border (the sidebar, the sessions column, or both together) starts `FLOATING_REVEAL_LEFT_GAP` in from it, so a thin gap shows between the window's border and the panel; its width, top and bottom are unchanged. The work area frame's gutter (6pt) already is such a gap, so the larger of the two applies. The hover zone still reaches the window's very edge: the edge strip stays where it is, and the native keep zone while the panel is out (`keep` in GhostexGpuiNativeRevealUpdate) runs from the window's left edge, so the gap does not close the panel. A panel beside a docked sidebar is not at the border and does not change.
    pub(crate) fn floating_reveal_left_inset(&self) -> f32 {
        if self.floating_reveal_content().rail {
            return self.main_window_edge;
        }
        // The rail stays at the window's left edge, so a panel floats beside it (app/sidebar_rail/).
        let rail = self.sidebar_rail_width();
        let folded = self.floating_sidebar_folded();
        if folded && self.sidebar_closes_to_column() && !self.floating_reveal_content().sidebar {
            // Only the sidebar takes the column's place.
            rail + self.sidebar_closed_extent()
        } else if folded && rail > 0.0 {
            // Beside the rail the work area card starts at the rail's edge with no gutter
            // (`work_area_frame_left_gutter`), and so does the panel, level with the card.
            rail
        } else if folded {
            rail + self
                .floating_reveal_card_inset(self.floating_reveal_content())
                .max(FLOATING_REVEAL_LEFT_GAP)
        } else {
            rail + self.sidebar_width + SIDEBAR_DIVIDER_WIDTH
        }
    }

    /// The width the panel opens from: the narrow column's, whose place the sidebar takes.
    ///
    /// With the rail it opens from the docked sidebar's width, its line on the work area card's,
    /// so that sidebar moves aside. Once the rail is pinned under it, only the sidebar leaves.
    pub(crate) fn floating_reveal_closed_width(&self) -> f32 {
        let content = self.floating_reveal_content();
        if content.rail {
            return if !self.sidebar_layout_collapsed() && !content.agents_column {
                self.sidebar_width + FLOATING_RAIL_PANEL_EDGE
            } else if self.floating_reveal.rail_staying {
                crate::app::sidebar_rail::RAIL_WIDTH
            } else {
                0.0
            };
        }
        if self.floating_sidebar_folded()
            && self.sidebar_closes_to_column()
            && self.floating_reveal_content().sidebar
        {
            self.sidebar_closed_extent()
        } else {
            0.0
        }
    }

    /// Whether the panel's content stands still at its left edge as it opens, instead of coming
    /// in with its right edge: what it opens from is its own left part.
    pub(crate) fn floating_reveal_opens_from_left(&self) -> bool {
        self.floating_reveal_closed_width() > 0.0
            && (!self.floating_reveal_content().rail || self.sidebar_layout_collapsed())
    }

    /// The strip is the collapsed sidebar's place in the body row. Docked, the sidebar's own left
    /// 10px is the trigger instead (`handle_floating_reveal_sidebar_edge_move`).
    ///
    /// With the rail on, the strip starts right of the rail (`floating_reveal_edge_x`), so it never
    /// covers the rail's buttons (app/sidebar_rail/).
    ///
    /// The column has the pointer itself, and is there to be pressed (native_sidebar/narrow_column.rs).
    pub(crate) fn floating_reveal_edge_strip_visible(&self) -> bool {
        self.sidebar_layout_collapsed()
            && !self.sidebar_closes_to_column()
            // A dialog drawn in the window covers its edge too.
            && self.in_window_modal.is_none()
    }

    /// Where the strip starts: the window's left edge, or right of the rail when it shows.
    pub(crate) fn floating_reveal_edge_x(&self) -> f32 {
        self.sidebar_rail_width()
    }

    /// The sidebar's left 10px arms the reveal of a folded sessions column while the sidebar is
    /// docked. The sidebar reads its own pointer position; nothing is layered over its rows.
    ///
    /// With the rail hidden it brings that and moves the sidebar aside, and where a sessions
    /// column is folded too, the top half does the one and the bottom half the other, as the
    /// strip's halves do.
    pub(crate) fn handle_floating_reveal_sidebar_edge_move(&mut self, x: f32, top_half: bool) {
        let available = self.floating_reveal_available();
        let rail = available.rail && (top_half || !available.agents_column);
        // A menu or a field of the docked sidebar's stays where it is.
        let busy = self.native_sidebar.menu.is_some()
            || self.native_sidebar.name_editor.is_some()
            || self.native_sidebar.space_start.maker.is_some()
            || self.sidebar_rail_holds_reveal()
            || self.floating_reveal.held.is_some();
        let armed = !self.sidebar_layout_collapsed()
            && (available.agents_column || available.rail)
            && !(rail && busy)
            // The sidebar starts right of the rail, when it shows (app/sidebar_rail/).
            && (0.0..FLOATING_REVEAL_EDGE_WIDTH)
                .contains(&(x - self.main_window_edge - self.sidebar_rail_width()));
        if armed && self.floating_reveal.panel.is_none() {
            self.floating_reveal.want = FloatingRevealContent {
                sidebar: rail,
                agents_column: !rail,
                rail: false,
            };
        }
        self.floating_reveal.edge_hovered = armed;
    }

    /// The edge strip has the pointer, in the half that asks for `want`.
    ///
    /// CDXC:Sidebar 2026-12-17 WHY:
    /// User: "i have remote screen in the rail, and i have the sidebar collapsed, when i click on remote screen button it shows this pop up, then when i move my mouse to try hover on the items to select one it just expands the rail and blocks me every time". A rail menu hangs beside the rail, over the left-edge strip, so the pointer crosses the strip on its way to the menu's rows. While a rail menu is open the strip arms nothing, as the rail's own hover reveal already waits (`hold_sidebar_rail_reveal_for_menu`). The same while the rail's other icons are open (`sidebar_rail_holds_reveal`).
    pub(crate) fn arm_floating_reveal_from_strip(&mut self, want: FloatingRevealContent) {
        if self.sidebar_rail_holds_reveal() || self.floating_reveal.held.is_some() {
            return;
        }
        if self.floating_reveal.panel.is_none() {
            self.floating_reveal.want = want;
        }
        self.floating_reveal.edge_hovered = true;
    }

    /// The pointer left a trigger without opening anything, so nothing is asked for any more.
    pub(crate) fn disarm_floating_reveal_edge(&mut self) {
        self.floating_reveal.edge_hovered = false;
        if self.floating_reveal.panel.is_none() && self.floating_reveal.requested_until.is_none() {
            self.floating_reveal.want = FloatingRevealContent::default();
        }
    }

    /// CDXC:Sidebar 2026-09-21 DECISION:
    /// User: clicking a session row in the sidebar, and creating a new agent, open the floating
    /// sessions pane while an expanded view has folded the sessions column away, with the sidebar
    /// collapsed or shown, and the pane takes the keyboard so typing lands in the terminal or chat
    /// right away. It is a reveal asked for by name, so it waits the usual grace for the pointer
    /// and slides away if the pointer never comes. A floating sidebar that is already out stays.
    pub(crate) fn reveal_floating_sessions(&mut self, cx: &mut gpui::Context<Self>) {
        if !self.floating_reveal_available().agents_column {
            return;
        }
        let keeps_sidebar = self
            .floating_reveal
            .panel
            .as_ref()
            .is_some_and(|panel| panel.content.sidebar);
        self.floating_reveal.want = FloatingRevealContent {
            sidebar: keeps_sidebar,
            agents_column: true,
            rail: false,
        };
        self.update_floating_reveal(true, false, cx);
        self.schedule_floating_reveal_focus(cx);
    }

    /// After a click on a row. One that is kept until its computer is connected has nothing to show
    /// yet (app/row_wait.rs reveals it then).
    pub(crate) fn reveal_opened_session(&mut self, row_id: &str, cx: &mut gpui::Context<Self>) {
        if self.row_waiting_for_its_computer() != Some(row_id) {
            self.reveal_floating_sessions(cx);
        }
    }

    /// What is folded away and could float back.
    pub(crate) fn floating_reveal_available(&self) -> FloatingRevealContent {
        let rail = !self.gx_air_on()
            && (!crate::app::sidebar_rail::sidebar_rail_kept_open()
                || self.floating_reveal.rail_staying);
        FloatingRevealContent {
            rail,
            // A docked one moves aside for the rail.
            sidebar: rail
                || self.sidebar_collapsed
                || self.sidebar_hidden_for_narrow_window
                || self.floating_reveal.pinning,
            agents_column: self.view_panel_maximized() && !self.islands_on(),
        }
    }

    /// What the panel carries: what the gesture asked for, of what is folded away.
    pub(crate) fn floating_reveal_content(&self) -> FloatingRevealContent {
        let available = self.floating_reveal_available();
        let want = self.floating_reveal.want;
        FloatingRevealContent {
            rail: want.sidebar && available.rail,
            sidebar: want.sidebar && available.sidebar,
            agents_column: want.agents_column && available.agents_column,
        }
    }

    pub(crate) fn floating_reveal_width_for(&self, content: FloatingRevealContent) -> f32 {
        let span = (self.main_window_bounds.size.width.as_f32()
            - self.floating_reveal_left_inset())
        .max(1.0);
        let sidebar = if content.sidebar {
            self.sidebar_width
        } else {
            0.0
        };
        let rail = if content.sidebar && content.agents_column {
            FLOATING_REVEAL_RAIL_WIDTH
        } else {
            0.0
        };
        let column = if content.agents_column {
            FLOATING_REVEAL_AGENTS_COLUMN_WIDTH
        } else {
            0.0
        };
        let icons = match (content.rail, content.agents_column) {
            (false, _) => 0.0,
            (true, false) => crate::app::sidebar_rail::RAIL_WIDTH + FLOATING_RAIL_PANEL_EDGE,
            (true, true) => {
                crate::app::sidebar_rail::RAIL_WIDTH + crate::app::helpers::WORK_AREA_FRAME_BORDER
            }
        };
        (icons + sidebar + rail + column).clamp(1.0, span)
    }

    /// macOS: the main window shows its own traffic lights, with the sidebar docked or hidden, and
    /// in full screen, where macOS shows them only with the menu bar and the floating sidebar does
    /// not carry them, but not under a Live page that has the whole window
    /// (native_inbox/in_window.rs). Always false on Windows and Linux, which have no lights on the left.
    pub(crate) fn window_controls_shown(&self) -> bool {
        !self.window_lights_away && window_controls_state(self.main_window_fullscreen).0
    }

    /// The window's top-left keeps room for its traffic lights (`sidebar_toggle_leading_x`).
    pub(crate) fn window_controls_reserved(&self) -> bool {
        window_controls_state(self.main_window_fullscreen).1
    }

    /// macOS: the window's traffic lights sit in the rail's top slot, so the rail's icons start one
    /// slot lower, its line beside the docked sidebar starts under the top row, and with the sidebar
    /// collapsed the rail's glass reaches under them as a tab the work area's corner steps around
    /// (`work_area_card_notch`). Never in full screen, where the window shows no lights.
    pub(crate) fn window_lights_in_rail(&self) -> bool {
        #[cfg(not(ghostex_web))]
        if self.gx_air_on() {
            return false;
        }
        cfg!(all(target_os = "macos", not(ghostex_web))) && self.window_controls_reserved()
    }

    /// The floating panel carrying `content` runs the window's full height and shows the main
    /// window's own traffic lights in its top row, where the window keeps them
    /// (`workspace_traffic_light_position`; native/macos/GpuiSidebarReveal.m lends them back).
    /// Only a panel that carries the hidden sidebar does: it is then at the window's left edge,
    /// where the lights belong. A sessions column alone keeps today's place under the header.
    ///
    /// CDXC:Sidebar 2026-11-06 DECISION:
    /// GitHub #432 (maintainer: "seems very minor but sure do it why not"): with the sidebar hidden the floating sidebar carries the traffic lights in its top row, as in Arc and Dia, and its content stays as it is (the maintainer designs that row himself). The row only keeps the lights clear: it starts past them by the docked row's reserve, so its right-aligned buttons narrow before they reach the green light, and it holds the lights' centre line as the docked row does (native_sidebar/navigation.rs).
    ///
    /// Since 2026-12-07 the window keeps its lights in the rail's top slot, and the panel, which
    /// starts at the rail's edge from the window's top, runs over the green light; it shows them
    /// through its holes all the way through its slide (`wantWindowLights:`), so they stay visible
    /// and clickable (CDXC:Titlebar 2026-12-07 DECISION in helpers/work_area_frame.rs).
    pub(crate) fn floating_reveal_carries_window_controls(
        &self,
        content: FloatingRevealContent,
    ) -> bool {
        cfg!(target_os = "macos")
            && !self.main_window_fullscreen
            && self.floating_reveal_full_height(content)
    }

    /// The floating sidebar's top row while the panel shows the window's lights at its start: the
    /// window x its buttons may start at (the docked row's reserve) and how much lower than the
    /// docked row's the lights sit in the panel (native_sidebar/navigation.rs). None while it shows
    /// no lights. The lights sit in and down by the work area frame's gutter and so does the panel
    /// (`floating_reveal_card_inset`), so in the panel they sit at AppKit's own place.
    ///
    /// A panel that joins the rail (`floating_panel_joins_rail`) starts at the window's top, a
    /// frame gutter above the lights' row, so its row starts that much lower, and its buttons start
    /// past the lights' tab (`mac_lights_tab_button_x`), as the header's do.
    pub(crate) fn floating_sidebar_lights_row(&self) -> Option<(f32, f32)> {
        let content = self.floating_reveal_content();
        self.floating_reveal_carries_window_controls(content)
            .then(|| {
                if self.floating_panel_joins_rail(content) {
                    (
                        crate::app::helpers::mac_lights_tab_button_x(),
                        crate::app::helpers::WORK_AREA_FRAME_MARGIN,
                    )
                } else {
                    (crate::app::helpers::sidebar_toggle_leading_x(true), 0.0)
                }
            })
    }

    /// The step the floating panel carrying `content` takes from its top-left corner around the
    /// window's lights, in the panel's own coordinates: the tab under the lights that the work area
    /// card steps around with the sidebar hidden, the same shape at the same place in the window
    /// (`window_lights_tab`), here from the window's top. Only a panel that joins the rail has one.
    /// The native panel leaves the step out of its shape (`layoutCornerMask` in
    /// native/macos/GpuiSidebarReveal.m), so what shows there is the main window's own tab, which it
    /// paints in the rail's colour whether a panel is open or not (`work_area_card_notch_tab_color`).
    ///
    /// CDXC:Titlebar 2026-12-08 DECISION:
    /// User, on the window top page (Q797 and Q798, "Looks right, build it"), of the floating sidebar and the floating chat the rail's hover opens: the window buttons sat in "a darker box" with its own outline beside the panel. The panel left out the tab the work area card steps around (the Q776 step of the same day), so the window's tab showed there in the rail's darker colour, with the panel's hairline around it. The panel then ran from the rail's edge across the top with no step, showing the lights through its holes (`wantWindowLights:` in native/macos/GpuiSidebarReveal.m), and the main window painted the panel's colour on what the holes and the rail's top slot showed. Superseded by the third decision below.
    ///
    /// CDXC:Titlebar 2026-12-08 DECISION:
    /// User, on the build of the decision above (its corner under the green light pointed at, the floating sidebar open over an art theme): "are u sure it's live now? I see issues still same as before some of them". The main window painted the panel's colour over the rail's top slot too, and under glass the rail left that slot unpainted for it, but the main window's glass and the panel's are composed apart, so the slot came out a shade of its own: a box behind the red and yellow lights. The rail's column then kept the rail's own fill from the window's top down, and only the card's tab, which the panel's hole showed round the green light, took the panel's colour. Superseded by the decision below.
    ///
    /// CDXC:Titlebar 2026-12-08 DECISION:
    /// User, on the floating sidebar corner page (Q806, "B. Rail steps right"; A, one band of the panel's colour across the top, was the recommendation): with a floating panel open from the rail (the floating sidebar, and the floating chat, which shares the corner), the rail's colour steps right under the green button and the panel steps around that tab, so all three window buttons sit on the rail's colour. The main window draws the rail and the tab together, so they can't split into two shades: the tab is the same one it draws with the panel closed (Q775), the rail's fill and glass. No outline round the step: the panel draws no hairline along it (the earlier step had one, the "darker box"), only its right edge line from the work area card's top line down. Glass, art and opaque themes alike; the sidebar-hidden look and the pinned sidebar are unchanged, and full screen, Windows and Linux too. Supersedes both decisions above.
    pub(crate) fn floating_reveal_lights_tab(
        &self,
        content: FloatingRevealContent,
    ) -> Option<crate::app::element::WorkAreaCardNotch> {
        self.floating_panel_joins_rail(content).then(|| {
            crate::app::sidebar_rail::window_lights_tab(self.floating_reveal_left_inset(), 0.0)
        })
    }

    /// macOS, outside full screen: the full-height panel joins the rail as the docked
    /// sidebar does, square, from the window's top to its bottom, with no frame gutter around it, so
    /// rail and panel read as one piece of glass that takes the tab's place
    /// (`work_area_card_notch`); its top row lines up with the docked sidebar's.
    ///
    /// CDXC:Titlebar 2026-12-07 DECISION:
    /// User (window buttons page, Q776 "from top", whose mockup drew the panel from the window's top, square against the rail, its glass running on from the rail's): "Floating sidebar AND floating chat (sidebar collapsed, rail hovered): they start from the window's top and take the tab's place." Full screen keeps today's card inside the frame (`floating_reveal_card_inset`).
    pub(crate) fn floating_panel_joins_rail(&self, content: FloatingRevealContent) -> bool {
        self.window_lights_in_rail() && self.floating_reveal_full_height(content) && !content.rail
    }

    /// macOS: the panel carrying `content` floats the hidden sidebar, so it runs the window's full
    /// height from the top, in full screen too (where it carries no lights), unless the window keeps
    /// its own lights in its top-left with the sidebar collapsed (`floating_sidebar_full_height`). A
    /// sessions column alone keeps its place under the header, as on Windows and Linux.
    ///
    /// CDXC:Sidebar 2026-11-07 WHY:
    /// A contributor change from the GitHub #432 follow-up PR, not a maintainer decision (promote it to a DECISION if you agree with it). In full screen the floating sidebar runs the full height too, from the top of the screen as it does windowed, instead of sitting under the header; full screen shows no lights, so there are no holes and its top row starts at the top. It sits inside the work area frame like a card, as in Dia: inset from the window's top, left and bottom edges by the frame's gutter, its corners concentric with the window's, the lights inside it where the window shows them with the frame (`floating_reveal_card_inset`, `floating_panel_corner_radii` in host_macos.rs). The floating sidebar thus keeps one shape in every mode where it runs the full height (see `floating_sidebar_full_height` for when it does not) and never runs outside the frame.
    ///
    /// Outside full screen, the floating chat (the sessions column alone, while the
    /// sidebar is collapsed) is at the window's left too, beside the rail, so it runs from the top as
    /// well (`floating_panel_joins_rail`); in full screen it keeps its place under the header.
    pub(crate) fn floating_reveal_full_height(&self, content: FloatingRevealContent) -> bool {
        let at_window_corner = content.sidebar
            || (content.agents_column
                && self.sidebar_layout_collapsed()
                && self.window_lights_in_rail());
        at_window_corner && self.floating_sidebar_full_height()
    }

    /// macOS: the floating sidebar runs the window's full height.
    ///
    /// CDXC:Sidebar 2026-11-08 WHY:
    /// The full-height panel above came in the same week as `showWindowButtonsWhenSidebarCollapsed` (CDXC:Titlebar 2026-11-08 DECISION in helpers/work_area_frame.rs), and the user asked that the two not conflict ("keep in mind i added the setting to show/hide traffic lights when sidebar collapsed i think might conflict?"). With that setting on (its default) the window shows its own lights with the sidebar collapsed and the floating sidebar carries none, so a panel from the window's top would cover them and the header's toggles beside them for as long as it is open. One rule decides both: the panel runs full height (and is a card inside the frame) exactly when the window keeps no room for its lights, which is with the setting off (the panel carries the lights) and in full screen (no lights in the window).
    ///
    /// Superseded on 2026-12-07 (CDXC:Titlebar DECISION in helpers/work_area_frame.rs): the window
    /// always keeps its lights in its corner and the setting is gone, and the panel still runs from
    /// the top, joined to the rail (`floating_panel_joins_rail`), showing the lights through it
    /// (`floating_reveal_carries_window_controls`).
    pub(crate) fn floating_sidebar_full_height(&self) -> bool {
        cfg!(target_os = "macos")
    }

    /// The gutter the full-height panel keeps from the window's top, left and bottom edges: the work
    /// area frame's, so it sits inside the frame as a card; 0 for a panel under the header.
    pub(crate) fn floating_reveal_card_inset(&self, content: FloatingRevealContent) -> f32 {
        if self.floating_reveal_full_height(content)
            && !self.floating_panel_joins_rail(content)
            && !content.rail
        {
            crate::app::helpers::WORK_AREA_FRAME_MARGIN
        } else {
            0.0
        }
    }

    /// The panel's top in the main window: the window's top (inside the frame's gutter) while it
    /// floats the sidebar, otherwise the header's bottom, so the header keeps its controls and its
    /// drag band.
    ///
    /// With the rail it takes the window's whole left side on every system, in the docked
    /// sidebar's and the rail's own places.
    pub(crate) fn floating_reveal_top(&self, content: FloatingRevealContent) -> f32 {
        if content.rail {
            return self.main_window_edge;
        }
        if self.floating_reveal_full_height(content) {
            self.floating_reveal_card_inset(content)
        } else {
            crate::app::render::workarea_header::workarea_header_bottom_y()
        }
    }

    /// How far down the floating chat's sessions start while the panel floats them alone from the
    /// window's top beside the rail (`floating_reveal_full_height`): to the header's bottom, so the
    /// window's lights, which show through the panel there, sit on an empty band level with the work
    /// area's header and never over a message or a pane. 0 otherwise.
    pub(crate) fn floating_chat_lights_band(&self) -> f32 {
        let Some(content) = self
            .floating_reveal
            .panel
            .as_ref()
            .map(|panel| panel.content)
        else {
            return 0.0;
        };
        if !content.sidebar && self.floating_reveal_carries_window_controls(content) {
            (crate::app::render::workarea_header::workarea_header_bottom_y()
                - self.floating_reveal_top(content))
            .max(0.0)
        } else {
            0.0
        }
    }

    /// The window's own traffic lights show through the open panel over the header's start, so the
    /// header draws nothing there (its toggles hide; render/workarea_header/breadcrumb.rs and the
    /// header's copy of the sidebar row in native_sidebar/navigation.rs).
    ///
    /// CDXC:Sidebar 2026-11-07 WHY:
    /// The panel's holes sit half a point inside each light, but AppKit draws a light's rim partly transparent, so on a light or glass theme thin slivers of the toggle icons under it showed around the lights (GitHub #432 follow-up). Nothing the window draws there may depend on that inset.
    pub(crate) fn window_lights_over_header(&self) -> bool {
        self.floating_reveal.panel.as_ref().is_some_and(|panel| {
            self.floating_reveal_carries_window_controls(panel.content)
                    // Beside a docked sidebar the header is clear of the lights.
                    && (!panel.content.rail || self.sidebar_layout_collapsed())
        })
    }

    /// True while the sidebar is shown as the floating panel (the collapsed sidebar revealed from
    /// the left edge). A panel carrying only the sessions column sits beside a docked sidebar, so
    /// it does not count.
    pub(crate) fn floating_sidebar_shown(&self) -> bool {
        self.floating_reveal
            .panel
            .as_ref()
            .is_some_and(|panel| panel.content.sidebar)
    }

    /// True while the open panel is the only place the Agents workspace is rendered. Every terminal,
    /// chat and focus gate reads `agents_workspace_visible()`, which folds this in, so a session
    /// whose pane moved into the panel counts as on screen rather than as hidden.
    pub(crate) fn floating_reveal_hosts_agents_column(&self) -> bool {
        self.floating_reveal
            .panel
            .as_ref()
            .is_some_and(|panel| panel.content.agents_column)
    }
}

#[cfg(test)]
mod tests {
    use super::window_controls_state;

    #[test]
    fn only_a_window_outside_full_screen_keeps_room_for_the_lights() {
        let mac = cfg!(target_os = "macos");
        // full screen -> (lights shown, room kept)
        assert_eq!(window_controls_state(false), (mac, mac));
        assert_eq!(window_controls_state(true), (mac, false));
    }
}
