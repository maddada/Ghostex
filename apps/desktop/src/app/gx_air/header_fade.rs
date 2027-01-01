//! The fade of a chat passing under its name in Gx Air. It paints the window's own background again,
//! from the same shared code Gx Max draws it with (helpers/window_art.rs, helpers/window_glass.rs).

use gpui::{
    AnyElement, Bounds, Hsla, IntoElement as _, ObjectFit, Rgba, Styled as _, Window, canvas, fill,
    point, px, size,
};

use crate::GhostexGpuiApp;
use crate::app::consts::{GX_AIR_HEADER_HEIGHT, WORKAREA_HEADER_HEIGHT};
use crate::app::helpers::{
    gpui_session_chat_background_color, layer_over, window_art_on_screen, window_art_stylised,
    window_glass_active, workspace_background_color, workspace_column_background,
};

/// Where a chat under the header is gone, and where it is whole again.
const FADE_FROM: f32 = 34.0;
const FADE_TO: f32 = 72.0;
const FADE_STEP: f32 = 2.0;
/// The fade stays clear of the card's round corners.
const FADE_INSET: f32 = 12.0;

impl GhostexGpuiApp {
    /// The Inbox has a title of its own, so the row over it stays as low as Gx Max's.
    pub(crate) fn workarea_header_height(&self) -> f32 {
        if self.gx_air_on() && self.takeover_page_on().is_none() {
            GX_AIR_HEADER_HEIGHT
        } else {
            WORKAREA_HEADER_HEIGHT
        }
    }

    /// Whether a chat can fade out under Gx Air's header: what is behind it has to be known, which a
    /// see-through window's desktop is not.
    pub(crate) fn gx_air_chat_fades(&self) -> bool {
        self.gx_air_on() && (!window_glass_active() || window_art_on_screen().is_some())
    }

    /// Paints the background again over the chat's first lines, thinner and thinner downward. `docked` is
    /// the width of the columns beside the transcript, `panel` the one behind it on a dotted or ASCII
    /// artwork, which nothing in the transcript reaches out of.
    pub(crate) fn render_gx_air_header_fade(
        &self,
        docked: f32,
        panel: Option<(f32, Hsla)>,
    ) -> AnyElement {
        let art = window_art_on_screen().map(|(image, dim)| {
            let tint = layer_over(workspace_column_background(), Rgba::from(dim));
            let tint = panel.map_or(tint, |(_, color)| layer_over(color, tint));
            (image, tint)
        });
        let plain = gpui_session_chat_background_color();
        // A dotted or ASCII artwork is see-through around its dots.
        let under = window_art_stylised().then(|| workspace_background_color().opacity(1.0));
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let whole = Bounds {
                    origin: point(px(0.0), px(0.0)),
                    size: window.viewport_size(),
                };
                let bounds = match panel {
                    Some((width, _)) => bounds.intersect(&Bounds::centered_at(
                        bounds.center(),
                        size(px(width), bounds.size.height),
                    )),
                    None => bounds,
                };
                let strip = |top: f32, height: f32| Bounds {
                    origin: point(bounds.left(), bounds.top() + px(top)),
                    size: size(bounds.size.width, px(height)),
                };
                let paint = |top: f32, height: f32, shown: f32, window: &mut Window| {
                    let strip = strip(top, height);
                    let Some((image, tint)) = &art else {
                        window.paint_quad(fill(strip, plain.opacity(shown)));
                        return;
                    };
                    // The picture and its tint as one layer `shown` strong: at their own strengths
                    // the bare picture would shine through.
                    let over = tint.a * shown;
                    let shine = if over >= 1.0 {
                        1.0
                    } else {
                        shown * (1.0 - tint.a) / (1.0 - over)
                    };
                    if let Some(under) = under {
                        window.paint_quad(fill(strip, under.opacity(shine)));
                    }
                    let placed = ObjectFit::Cover.get_bounds(whole, image.size(0));
                    window.with_element_opacity(Some(shine), |window| {
                        let _ = window.paint_image(
                            strip,
                            placed,
                            Default::default(),
                            image.clone(),
                            0,
                            false,
                        );
                    });
                    window.paint_quad(fill(strip, Rgba { a: over, ..*tint }));
                };
                paint(0.0, FADE_FROM, 1.0, window);
                let mut top = FADE_FROM;
                while top < FADE_TO {
                    let through = (top + FADE_STEP / 2.0 - FADE_FROM) / (FADE_TO - FADE_FROM);
                    let shown = 1.0 - through * through * (3.0 - 2.0 * through);
                    paint(top, FADE_STEP, shown, window);
                    top += FADE_STEP;
                }
            },
        )
        .absolute()
        .top_0()
        .left(px(FADE_INSET))
        .right(px(docked.max(FADE_INSET)))
        .h(px(FADE_TO))
        .into_any_element()
    }
}
