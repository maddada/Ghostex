//! Toggle sidebar and the pointer: pinning the sidebar that floats, and closing the pinned one
//! under the pointer.

use gpui::Window;

use crate::app::core::*;
use crate::app::helpers::WORK_AREA_FRAME_MARGIN;

/// Sweeps the pointer has to be off the closed sidebar's place before the hover floats it again. The
/// window under a panel that just went hears of the pointer a moment late.
const SWEEPS_OUTSIDE: u8 = 3;

/// The place of the sidebar that was closed, which the pointer has to leave first.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RevealHeld {
    /// Its right edge, from the window's left.
    edge: f32,
    outside: u8,
}

impl RevealHeld {
    /// Notes where the pointer is (`None` off the window). Returns whether it has left.
    fn left(&mut self, pointer: Option<f32>) -> bool {
        self.outside = match pointer {
            Some(x) if x < self.edge => 0,
            _ => self.outside + 1,
        };
        self.outside >= SWEEPS_OUTSIDE
    }
}

impl GhostexGpuiApp {
    /// Toggle sidebar has just shown the sidebar.
    ///
    /// CDXC:Sidebar 2026-12-28 DECISION:
    /// User: "let's say [the sidebar is] collapsed, okay, and then it expands because I hovered on the sidebar, then if I click toggle sidebar it shouldn't play the animation over again. It's already expanded, I mean, so it shouldn't start over the animation, no". The floating panel stays, or goes on sliding in from where it is, while the docked sidebar opens under it: only the work area is seen to make room. The two draw the same picture meanwhile (`floating_sidebar_drawn_docked`), so the panel goes unseen once the docked sidebar is at rest (`finish_pinning_sidebar`).
    pub(crate) fn sidebar_shown_by_toggle(&mut self) {
        self.floating_reveal.held = None;
        self.floating_reveal.edge_hovered = false;
        self.floating_reveal.leaving = false;
        self.floating_reveal.pinning =
            self.floating_sidebar_shown() && !self.sidebar_layout_collapsed();
    }

    /// Toggle sidebar has just closed the sidebar. It goes once, and the left edge and the rail
    /// float nothing until the pointer has left its place.
    pub(crate) fn sidebar_closed_by_toggle(&mut self) {
        // The panel with the rail shows the docked sidebar, and goes with it.
        if std::mem::take(&mut self.floating_reveal.pinning) || self.floating_rail_out() {
            self.floating_reveal.leaving = true;
        }
        self.hold_floating_reveal_until_left();
    }

    /// Nothing floats out until the pointer has left the place of what has just gone.
    pub(crate) fn hold_floating_reveal_until_left(&mut self) {
        let rail = match self.floating_reveal_available().rail {
            true => crate::app::sidebar_rail::RAIL_WIDTH,
            false => self.sidebar_rail_width(),
        };
        self.floating_reveal.edge_hovered = false;
        self.floating_reveal.held = Some(RevealHeld {
            edge: rail + self.sidebar_width,
            outside: 0,
        });
    }

    /// Whether the sidebar is out of the layout as far as the floating panel is concerned: it keeps
    /// its place and its shape until the docked sidebar has taken over.
    pub(crate) fn floating_sidebar_folded(&self) -> bool {
        self.sidebar_layout_collapsed() || self.floating_reveal.pinning
    }

    /// Whether the panel draws the sidebar as the docked one under it does.
    pub(crate) fn floating_sidebar_drawn_docked(&self) -> bool {
        self.floating_sidebar_shown()
            && (self.floating_reveal.pinning || self.floating_reveal.leaving)
    }

    /// How far the docked sidebar's rows are from their place while it is pinned: on Windows and
    /// Linux the floating one starts under the header, so its rows are lower. They go up with the
    /// work area's edge.
    pub(crate) fn pinned_sidebar_rows_drop(&self, docked_top_row: f32) -> f32 {
        let floating_top_row = self.floating_reveal.top_row.get();
        if !self.floating_sidebar_drawn_docked()
            || floating_top_row == 0.0
            || self.floating_rail_out()
        {
            return 0.0;
        }
        let open = !self.sidebar_layout_collapsed();
        let sidebar = &self.panel_motion.sidebar;
        let opened = if sidebar.turns(open) {
            f32::from(u8::from(!open))
        } else if sidebar.frame().animating {
            sidebar.frame().opened
        } else {
            f32::from(u8::from(open))
        };
        let floating = self.floating_reveal_top(self.floating_reveal_content()) + floating_top_row;
        (floating - WORK_AREA_FRAME_MARGIN - docked_top_row) * (1.0 - opened)
    }

    /// Lets the hover float the sidebar again once the pointer has left the closed one's place.
    pub(super) fn release_held_reveal(&mut self, window: &Window) {
        if self.floating_reveal.panel.is_some() {
            return;
        }
        let pointer = self.pointer_x_in_window(window);
        if let Some(held) = &mut self.floating_reveal.held
            && held.left(pointer)
        {
            self.floating_reveal.held = None;
        }
    }

    /// Ends a pin: the docked sidebar rests where the panel stands, so the panel can go. It
    /// goes a sweep after the frame that says so, when that frame is on screen.
    pub(super) fn finish_pinning_sidebar(&mut self, cx: &mut gpui::Context<Self>) {
        if !self.floating_reveal.pinning {
            return;
        }
        if self.sidebar_layout_collapsed() {
            // A project switch or a narrow window took the docked sidebar away again: what floats
            // is the hover's.
            self.floating_reveal.pinning = false;
            self.floating_reveal.docked_drawn = false;
            return;
        }
        let sidebar = &self.panel_motion.sidebar;
        let drawn = !sidebar.turns(true) && !sidebar.frame().animating;
        if !std::mem::replace(&mut self.floating_reveal.docked_drawn, drawn) || !drawn {
            return;
        }
        self.floating_reveal.pinning = false;
        self.floating_reveal.docked_drawn = false;
        // With a rail that is still hidden the panel leaves with the pointer, and the sidebar
        // moves back into its place.
        if self.floating_rail_out() && !self.floating_reveal.rail_staying {
            return;
        }
        self.floating_reveal.want.sidebar = false;
        if !self.floating_reveal_content().agents_column {
            self.close_floating_reveal(cx);
        }
    }

    /// Ends the rail's pinning as `finish_pinning_sidebar` ends the sidebar's. Over a hidden sidebar
    /// the panel stays until the pointer leaves it.
    pub(super) fn finish_pinning_rail(&mut self, cx: &mut gpui::Context<Self>) {
        if !self.floating_reveal.rail_staying {
            return;
        }
        if !crate::app::sidebar_rail::sidebar_rail_kept_open() {
            self.floating_reveal.rail_staying = false;
            return;
        }
        if self.sidebar_layout_collapsed() || self.floating_reveal.pinning {
            return;
        }
        let rail = &self.panel_motion.rail;
        let drawn = !rail.turns(true) && !rail.frame().animating;
        if !std::mem::replace(&mut self.floating_reveal.docked_drawn, drawn) || !drawn {
            return;
        }
        self.close_floating_reveal(cx);
    }

    #[cfg(not(target_os = "macos"))]
    fn pointer_x_in_window(&self, window: &Window) -> Option<f32> {
        window
            .is_window_hovered()
            .then(|| window.mouse_position().x.as_f32())
    }
}
