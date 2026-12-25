//! Cuts an X11 window to a circle on a display that cannot draw see-through windows.

use x11rb::connection::Connection as _;
use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
use x11rb::protocol::xproto::{
    ChangeWindowAttributesAux, ClipOrdering, ConnectionExt as _, Rectangle,
};
use x11rb::rust_connection::RustConnection;

/// A connection for shaping one window, held while that window is open.
///
/// CDXC:AppModal 2026-12-25 WHY:
/// Without a compositing manager X11 ignores a window's transparent background, so an app modal's round X (window/modal_window_frame.rs) showed as a black square on the modal's corner, also while the X itself was hidden. There its window is cut to the circle, and to nothing while the X is hidden. The display fills a newly opened circle itself until the next frame arrives (seconds on a busy computer), so that fill is the X's own colour, not black. With a compositor the window is left alone, because the cut has hard edges.
pub(crate) struct RoundWindow {
    connection: RustConnection,
    window: u32,
    /// The diameter and fill last applied; `None` before the first.
    applied: Option<(u16, u32)>,
}

impl RoundWindow {
    /// `None` when a compositor draws the window's transparency (or the display can't be asked).
    pub(crate) fn without_compositor(window: u32) -> Option<Self> {
        let (connection, screen) = x11rb::connect(None).ok()?;
        let selection = connection
            .intern_atom(false, format!("_NET_WM_CM_S{screen}").as_bytes())
            .ok()?
            .reply()
            .ok()?
            .atom;
        let owner = connection
            .get_selection_owner(selection)
            .ok()?
            .reply()
            .ok()?
            .owner;
        (owner == x11rb::NONE).then_some(Self {
            connection,
            window,
            applied: None,
        })
    }

    /// Cuts the window to a circle `diameter` device pixels wide, or to nothing at 0. The circle
    /// shows `fill` (0xRRGGBB) until the window draws in it.
    pub(crate) fn cut(&mut self, diameter: u16, fill: u32) {
        if self.applied == Some((diameter, fill)) {
            return;
        }
        // The top byte is the alpha of a 32-bit window; other windows ignore it.
        let _ = self.connection.change_window_attributes(
            self.window,
            &ChangeWindowAttributesAux::new().background_pixel(0xff00_0000 | fill),
        );
        let rows = circle_rows(diameter);
        let shaped = self
            .connection
            .shape_rectangles(
                SO::SET,
                SK::BOUNDING,
                ClipOrdering::YX_BANDED,
                self.window,
                0,
                0,
                &rows,
            )
            .is_ok();
        if shaped && self.connection.flush().is_ok() {
            self.applied = Some((diameter, fill));
        }
    }
}

/// One rectangle per pixel row of a filled circle.
fn circle_rows(diameter: u16) -> Vec<Rectangle> {
    let radius = f32::from(diameter) / 2.0;
    (0..diameter)
        .map(|row| {
            let from_centre = f32::from(row) + 0.5 - radius;
            let half = (radius * radius - from_centre * from_centre)
                .max(0.0)
                .sqrt();
            let left = (radius - half).round();
            Rectangle {
                x: left as i16,
                y: row as i16,
                width: (2.0 * (radius - left)).max(1.0) as u16,
                height: 1,
            }
        })
        .collect()
}
