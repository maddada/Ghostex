//! Catch up's size button between the pin and the ×, and a double click on its header: its panel
//! fills the Ghostex window, then stands centered in it as before, and so on.
//!
//! CDXC:Coordinators 2026-12-28 DECISION:
//! User, with a picture of the header's ⋯, pin and ×: "add the same buttons we have for Live page here on the Catch up window please that shows up when I click on Catch up on the Inbox header (I don't see maximise and others)". Catch up wears the Live page window's own buttons (window/page_controls.rs), and its size button, the double click, the motion and the remembered state work as the Live page's do (window/visual_page_modal/window_fit.rs). It is drawn inside the Ghostex window, so there "fills" is that window and not the screen. Hide has no place here (the 2026-12-10 decision in inbox_catch_up.rs), and what belongs to one page stays in that page's own window, which Pop out opens.
//!
//! Every chat has the one state, kept in `gpui-catch-up-window.json` for the next Catch up, also
//! after a restart.

use super::look::{CardDeck as _, mix};
use super::*;
use gpui::{Bounds, Pixels, Point, Size, Window, point, size};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use web_time::Instant;

/// The motion a Live page's window has on macOS (native/macos/GpuiGhostexCapture.m
/// `GhostexGpuiCaptureGlideWindowToFrame`). This panel is the app's own drawing, so it has it on
/// every computer.
const GLIDE: Duration = Duration::from_millis(350);
const GLIDE_SPEED: f32 = 27.75;

const FILE: &str = "gpui-catch-up-window.json";

fn maximized_cell() -> &'static AtomicBool {
    static MAXIMIZED: OnceLock<AtomicBool> = OnceLock::new();
    MAXIMIZED.get_or_init(|| {
        let kept = std::fs::read_to_string(crate::app::helpers::ghostex_state_root().join(FILE))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
        AtomicBool::new(kept.is_some_and(|kept| kept["size"] == "maximized"))
    })
}

fn is_maximized() -> bool {
    maximized_cell().load(Ordering::Relaxed)
}

fn keep_maximized(maximized: bool) {
    maximized_cell().store(maximized, Ordering::Relaxed);
    let kept = json!({ "size": if maximized { "maximized" } else { "centered" } });
    let path = crate::app::helpers::ghostex_state_root().join(FILE);
    let _ = std::fs::write(path, kept.to_string());
}

/// Where the panel is in its window, and where it is going.
#[derive(Default)]
pub(crate) struct PanelSize {
    /// How much of the way to filling the window it had come when it last set off, and when.
    left_from: Option<(f32, Instant)>,
    now: Bounds<Pixels>,
    to: Bounds<Pixels>,
    /// The panel the cards' room was last laid out in.
    room_in: Bounds<Pixels>,
    /// How far the header's words start from its left while the panel fills the window, past the
    /// Mac's own window buttons.
    past_lights: f32,
}

/// How far one panel's corner and size are from another's, which is how far the cards' room in it
/// is too: everything around the room keeps its size.
pub(super) struct Apart(Point<Pixels>, Size<Pixels>);

impl Apart {
    fn between(from: Bounds<Pixels>, to: Bounds<Pixels>) -> Self {
        Self(
            to.origin - from.origin,
            size(
                to.size.width - from.size.width,
                to.size.height - from.size.height,
            ),
        )
    }

    pub(super) fn from(&self, room: Bounds<Pixels>) -> Bounds<Pixels> {
        Bounds::new(
            room.origin + self.0,
            size(
                (room.size.width + self.1.width).max(px(0.0)),
                (room.size.height + self.1.height).max(px(0.0)),
            ),
        )
    }
}

impl PanelSize {
    /// 0 centered, 1 filling the window.
    pub(super) fn filled(&self) -> f32 {
        let to = if is_maximized() { 1.0 } else { 0.0 };
        let Some((from, since)) = self.left_from.filter(|_| self.moving()) else {
            return to;
        };
        let turned = GLIDE_SPEED * since.elapsed().as_secs_f32();
        mix(from, to, 1.0 - (1.0 + turned) * (-turned).exp())
    }

    pub(super) fn moving(&self) -> bool {
        self.left_from
            .is_some_and(|(_, since)| since.elapsed() < GLIDE)
    }

    /// The panel for this frame, `centered` large while it does not fill `window`, on whole points.
    pub(super) fn place(&mut self, window: Size<Pixels>, centered: Size<Pixels>) -> Bounds<Pixels> {
        let at = |filled: f32| {
            let side = |room: Pixels, centered: Pixels| {
                let gap = (room - centered) * 0.5 * (1.0 - filled);
                (gap.round(), (room - gap).round() - gap.round())
            };
            let (x, width) = side(window.width, centered.width);
            let (y, height) = side(window.height, centered.height);
            Bounds::new(point(x, y), size(width, height))
        };
        self.to = at(if is_maximized() { 1.0 } else { 0.0 });
        self.now = at(self.filled());
        self.now
    }

    pub(super) fn goes_to(&self) -> Bounds<Pixels> {
        self.to
    }

    /// The cards' room is laid out in the panel as it is this frame.
    pub(super) fn room_laid_out(&mut self) {
        self.room_in = self.now;
    }

    /// From the room as it was last laid out to this frame's.
    pub(super) fn since_room(&self) -> Apart {
        Apart::between(self.room_in, self.now)
    }

    /// From this frame's room to the one the panel comes to rest with.
    pub(super) fn still_to_go(&self) -> Apart {
        Apart::between(self.now, self.to)
    }

    /// The panel's corners: `centered`, and the window's own where it fills it.
    pub(super) fn corners(&self, centered: f32) -> f32 {
        #[cfg(all(target_os = "macos", not(ghostex_web)))]
        let window = if self.past_lights > 0.0 {
            crate::app::element::MACOS_WINDOW_CORNER_RADIUS
        } else {
            0.0
        };
        #[cfg(not(all(target_os = "macos", not(ghostex_web))))]
        let window = 0.0;
        mix(centered, window, self.filled())
    }

    /// Where the header's words start, `centered` from its left while it does not fill the window.
    pub(super) fn header_left(&self, centered: f32) -> f32 {
        mix(centered, centered.max(self.past_lights), self.filled())
    }
}

impl NativeChatView {
    /// Whether the window has the Mac's window buttons, which are gone in full screen. From the
    /// chat's draw.
    pub(in crate::app::native_chat) fn note_catch_up_window(&mut self, window: &Window) {
        self.look_mut().size.past_lights =
            if cfg!(all(target_os = "macos", not(ghostex_web))) && !window.is_fullscreen() {
                crate::app::helpers::work_area_frame::mac_lights_tab_button_x()
            } else {
                0.0
            };
    }

    pub(super) fn catch_up_size_button(
        &self,
        glass: ControlGlass,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        size_button("inbox-catch-up-size", is_maximized(), glass, scale).on_click(cx.listener(
            |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_catch_up_size(cx);
            },
        ))
    }

    /// The header beside its buttons, which answers a double click as the size button does: on the
    /// second press, since Windows tells no click count with the release.
    pub(super) fn catch_up_size_band(band: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        band.on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                if event.click_count == 2 {
                    this.toggle_catch_up_size(cx);
                }
            }),
        )
    }

    fn toggle_catch_up_size(&mut self, cx: &mut Context<Self>) {
        let moves = !cx.reduce_motion();
        let go = move |this: &mut Self, cx: &mut Context<Self>| {
            let panel = &mut this.look_mut().size;
            panel.left_from = moves.then(|| (panel.filled(), Instant::now()));
            keep_maximized(!is_maximized());
            this.redraw_deck(cx);
        };
        // Pressed again on the way, the page's picture is already there.
        if self.look().size.moving() {
            go(self, cx);
        } else {
            self.with_page_picture(moves, go, cx);
        }
    }
}
