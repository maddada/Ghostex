//! What Gx Air's window is drawn on: one ground under the sidebar and one under the chat, with
//! nothing painted between them and what is on them, and the fade of a chat passing under its name.

use gpui::{
    AnyElement, Background, Bounds, Hsla, IntoElement as _, ObjectFit, Rgba, Styled as _, Window,
    canvas, fill, point, px, size,
};

use crate::GhostexGpuiApp;
use crate::app::consts::{GX_AIR_HEADER_HEIGHT, WORKAREA_HEADER_HEIGHT};
use crate::app::helpers::{
    WORK_AREA_FRAME_MARGIN, chrome_ink, chrome_uses_light_appearance, layer_over,
    sidebar_chrome_gradient_bottom_color, sidebar_chrome_gradient_top_color,
    theme_own_accent_for_variant, window_art_on_screen, window_glass_active,
    workspace_background_color, workspace_column_background,
};

/// How much of the theme's colour lights the top of the sidebar and of the chat.
const SIDEBAR_LIGHT: f32 = 0.13;
const CHAT_LIGHT: f32 = 0.09;
/// In light mode, where a colour shows sooner.
const LIGHT_MODE: f32 = 0.5;
/// Where a chat under the header is gone, and where it is whole again.
const FADE_FROM: f32 = 34.0;
const FADE_TO: f32 = 72.0;
const FADE_STEP: f32 = 2.0;
/// The fade stays clear of the card's round corners.
const FADE_INSET: f32 = 12.0;

/// A ground that is lit at the top and the theme's own colour at the bottom.
///
/// CDXC:GxAir 2026-12-26 DECISION:
/// User, of Gx Air on a theme with a plain background (one flat near-black from edge to edge): "the bg here is very bad pls help make it way better, something like the chat view bg". A theme's artwork or see-through window shows in Gx Air exactly as in Gx Max. A plain theme is lit from the top in its own colour, softly, and nothing in the window paints a flat colour over that.
#[derive(Clone, Copy)]
struct Ground {
    top: Rgba,
    bottom: Rgba,
}

impl Ground {
    fn lit(top: Hsla, bottom: Hsla, strength: f32) -> Self {
        let light = chrome_uses_light_appearance();
        let strength = if light {
            strength * LIGHT_MODE
        } else {
            strength
        };
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        let glow = theme_own_accent_for_variant(settings.object(), light)
            .map_or(Hsla::from(chrome_ink()).opacity(0.6), |rgb| {
                gpui::rgb(rgb).into()
            });
        Self {
            top: top.blend(glow.opacity(strength)).into(),
            bottom: bottom.into(),
        }
    }

    fn chat() -> Self {
        let base = workspace_background_color();
        Self::lit(base, base, CHAT_LIGHT)
    }

    fn sidebar() -> Self {
        Self::lit(
            sidebar_chrome_gradient_top_color(),
            sidebar_chrome_gradient_bottom_color(),
            SIDEBAR_LIGHT,
        )
    }

    fn fill(self) -> Background {
        gpui::linear_gradient(
            180.0,
            gpui::linear_color_stop(self.top, 0.0),
            gpui::linear_color_stop(self.bottom, 1.0),
        )
    }

    fn at(self, share: f32) -> Rgba {
        let mix = |top: f32, bottom: f32| top + (bottom - top) * share.clamp(0.0, 1.0);
        Rgba {
            r: mix(self.top.r, self.bottom.r),
            g: mix(self.top.g, self.bottom.g),
            b: mix(self.top.b, self.bottom.b),
            a: 1.0,
        }
    }
}

impl GhostexGpuiApp {
    /// The chat card's fill in Gx Air on a plain theme.
    pub(crate) fn gx_air_chat_ground(&self) -> Option<Background> {
        (self.gx_air_on() && !window_glass_active()).then(|| Ground::chat().fill())
    }

    /// The sidebar's and the frame's fill in Gx Air on a plain theme.
    pub(crate) fn gx_air_sidebar_ground(&self) -> Option<Background> {
        (self.gx_air_on() && !window_glass_active()).then(|| Ground::sidebar().fill())
    }

    /// A pane's own fill in the chat's card: none in Gx Air, whose ground shows through.
    pub(crate) fn pane_fill(&self, color: Hsla) -> Hsla {
        if self.gx_air_on() {
            gpui::transparent_black()
        } else {
            crate::app::helpers::glass_clear(color)
        }
    }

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

    /// Paints the ground again over the chat's first lines, thinner and thinner downward. `docked` is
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
        let ground = Ground::chat();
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
                let card = whole.size.height.as_f32() - 2.0 * WORK_AREA_FRAME_MARGIN;
                let strip = |top: f32, height: f32| Bounds {
                    origin: point(bounds.left(), bounds.top() + px(top)),
                    size: size(bounds.size.width, px(height)),
                };
                let paint = |top: f32, height: f32, shown: f32, window: &mut Window| {
                    let strip = strip(top, height);
                    let Some((image, tint)) = &art else {
                        let stop = |at: f32, end| {
                            let color = Hsla::from(ground.at(at / card)).opacity(shown);
                            gpui::linear_color_stop(color, end)
                        };
                        let lit =
                            gpui::linear_gradient(180.0, stop(top, 0.0), stop(top + height, 1.0));
                        window.paint_quad(fill(strip, lit));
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
