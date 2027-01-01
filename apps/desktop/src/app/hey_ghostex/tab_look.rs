//! How the pill at the screen's edge looks: a microphone, and while the mouse is on it the Ghostex
//! logo, what Hey Ghostex is doing and a × beside it. `tab.rs` has what it does.
//!
//! CDXC:HeyGhostex 2026-12-27 DECISION: User: "let's make it just mic icon and ghostex logo inside the pop over not outside it" and "i dont like it's color in dark mode pls make it look nicer"; they picked "Dark glass" (Q3113) on the Live page. Of the microphone at rest: "center the mic here pls it's shifted left to my eyes". It was in the middle, but the pill runs into the screen's edge and only its other side shows a border and round corners, so it stands a little nearer to the edge.

use gpui::prelude::*;
use gpui::{
    AnyElement, Bounds, Context, Corners, DispatchPhase, Font, FontWeight, Hsla, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, SharedString, Subscription, WeakEntity,
    Window, WindowBackgroundAppearance, canvas, div, linear_color_stop, linear_gradient, point, px,
    rgb, size,
};
use image::RgbaImage;

use super::card::app_icon;
use super::floating::watch;
use super::picture::INK;
use super::tab::SYSTEM_BLURS;
use crate::GhostexGpuiApp;
use crate::app::ghostex_capture::glass::{SolidPalette, one_side_rounded};
use crate::app::ghostex_capture::own_window;
use crate::app::ghostex_capture::platform::{self, NativeWindow};
use crate::app::helpers::window_glass_active;

/// The pill at rest, and how high it is open.
pub(super) const WIDE: f32 = 29.0;
pub(super) const HIGH: f32 = 38.0;
pub(super) const OPEN_HIGH: f32 = 52.0;
const RADIUS: f32 = 12.0;
const MICROPHONE: f32 = 16.0;
/// From the microphone to the screen's edge.
const TO_EDGE: f32 = 5.0;
const LOGO: f32 = 24.0;
pub(super) const TEXT: f32 = 12.0;
const GAP: f32 = 10.0;
const CLOSE: f32 = 28.0;
const UNDO: f32 = 54.0;
const START: f32 = 68.0;

/// Everything of the open pill but its words.
pub(super) fn around_words(note: bool) -> f32 {
    WIDE + LOGO + 3.0 * GAP + 8.0 + if note { UNDO } else { CLOSE + GAP + START }
}

pub(super) fn font(title: bool) -> Font {
    Font {
        weight: if title {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::NORMAL
        },
        ..gpui::font(".SystemUIFont")
    }
}

/// Fills the small pill on `picture`, a picture of where the open one goes, with what is beside it.
pub(super) fn without_pill(picture: &mut RgbaImage, scale: f32, on_left: bool) {
    let (width, height) = picture.dimensions();
    let wide = ((WIDE * scale).ceil() as u32 + 1).min(width / 2);
    let high = (HIGH * scale).ceil() as u32 + 2;
    let top = height.saturating_sub(high) / 2;
    for y in top..(top + high).min(height) {
        for x in 0..wide {
            let (to, from) = if on_left {
                (x, 2 * wide - 1 - x)
            } else {
                (width - 1 - x, width - 2 * wide + x)
            };
            let beside = *picture.get_pixel(from, y);
            picture.put_pixel(to, y, beside);
        }
    }
}

struct Colors {
    light: bool,
    fill: Hsla,
    /// Over the picture of what is behind it, which is dimmed already.
    over_picture: Hsla,
    edge: Hsla,
    sheen: f32,
    strong: Hsla,
    body: Hsla,
    muted: Hsla,
    faint: Hsla,
    hover: Hsla,
}

impl Colors {
    fn now() -> Self {
        let c = SolidPalette::resolve();
        let glass = window_glass_active();
        if c.light {
            return Self {
                light: true,
                fill: c.surface.opacity(if glass { 0.8 } else { 1.0 }),
                over_picture: c.surface.opacity(0.7),
                edge: gpui::black().opacity(0.14),
                sheen: 0.4,
                strong: c.strong,
                body: c.body,
                muted: c.muted,
                faint: c.faint,
                hover: gpui::black().opacity(0.07),
            };
        }
        let night: Hsla = rgb(0x111118).into();
        Self {
            light: false,
            // Without the system's blur nothing is blurred behind it at rest: a white page makes it as dark as it is open.
            fill: night.opacity(match glass {
                true if !SYSTEM_BLURS => 0.88,
                true => 0.76,
                false => 1.0,
            }),
            over_picture: night.opacity(0.5),
            edge: gpui::white().opacity(0.22),
            sheen: 0.12,
            strong: gpui::white(),
            body: rgb(0xf2f3f7).into(),
            muted: rgb(0xc3c6d1).into(),
            faint: rgb(0xa4a7b3).into(),
            hover: gpui::white().opacity(0.14),
        }
    }
}

pub(super) struct TabView {
    app: WeakEntity<GhostexGpuiApp>,
    background: WindowBackgroundAppearance,
    /// The pill as the system knows it: what it blurs, and what takes clicks.
    blurred: Vec<(Bounds<Pixels>, Pixels)>,
    clicked: Option<Bounds<Pixels>>,
    /// In the last two frames.
    drawn: [Option<Bounds<Pixels>>; 2],
    see_through: bool,
    _observe: Subscription,
}

type Act = fn(&mut GhostexGpuiApp, &mut Context<GhostexGpuiApp>);

impl TabView {
    pub(super) fn new(app: WeakEntity<GhostexGpuiApp>, cx: &mut Context<Self>) -> Self {
        Self {
            _observe: watch(&app, cx),
            app,
            background: WindowBackgroundAppearance::Transparent,
            blurred: Vec::new(),
            clicked: None,
            drawn: [None; 2],
            see_through: own_window::see_through_windows(),
        }
    }

    /// The system blurs behind the pill and nowhere else in its window (as the capture button's
    /// `sync_glass`). Elsewhere it is a picture (`Tab::glass`).
    ///
    /// CDXC:HeyGhostex 2026-12-27 WHY: macOS shows a new blur region a frame or two before the pill drawn with it, a pale patch beside a pill that opens. So there the blur never gets bigger than the pill was two frames before.
    fn blur(&mut self, pill: Bounds<Pixels>, on_left: bool, window: &Window) {
        let before = self.drawn;
        self.drawn = [before[1], Some(pill)];
        let smaller = before
            .into_iter()
            .flatten()
            .find(|before| *before != pill && pill.intersect(before) == *before);
        let pill = match smaller {
            Some(smaller) if cfg!(target_os = "macos") => {
                window.request_animation_frame();
                smaller
            }
            _ => pill,
        };
        let glass = window_glass_active() && SYSTEM_BLURS;
        // Windows cuts the window to it, so there it also says what takes clicks.
        if glass || cfg!(target_os = "windows") {
            let region = if SYSTEM_BLURS {
                one_side_rounded(pill, px(RADIUS), on_left)
            } else {
                // The cut has hard edges: the pill draws its own round corners.
                vec![(pill, px(0.0))]
            };
            if region != self.blurred {
                // Before the blur, so it never covers the whole window.
                window.set_background_blur_region(region.clone());
                self.blurred = region;
            }
        }
        let background = if glass {
            WindowBackgroundAppearance::Blurred
        } else {
            WindowBackgroundAppearance::Transparent
        };
        if background != self.background {
            window.set_background_appearance(background);
            self.background = background;
        }
        #[cfg(target_os = "macos")]
        if glass {
            crate::app::helpers::apply_frosted_menu_blur(window);
        }
    }

    /// Clicks beside the pill go to the app under them.
    fn takes_clicks(
        &mut self,
        pill: Bounds<Pixels>,
        on_left: bool,
        own: Option<(NativeWindow, f32)>,
        cx: &mut gpui::App,
    ) {
        if cfg!(target_os = "windows") || self.clicked == Some(pill) {
            return;
        }
        let Some((native, scale)) = own else {
            return;
        };
        self.clicked = Some(pill);
        let see_through = self.see_through;
        let regions: Vec<_> = one_side_rounded(pill, px(RADIUS), on_left)
            .into_iter()
            .map(|(bounds, radius)| platform::Region {
                bounds,
                radius,
                around: px(0.0),
                see_through,
            })
            .collect();
        cx.defer(move |_| platform::set_window_regions(native, &regions, scale));
    }

    fn button(
        &self,
        id: &'static str,
        name: &'static str,
        act: Act,
        colors: &Colors,
    ) -> gpui::Stateful<gpui::Div> {
        let app = self.app.clone();
        let hover = colors.hover;
        div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(ghostex_i18n::tr(name).to_string())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(px(CLOSE))
            .rounded(px(7.0))
            .cursor_pointer()
            .hover(move |button| button.bg(hover))
            // Not a press on the pill.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                let _ = app.update(cx, |app, cx| act(app, cx));
            })
    }
}

/// Follows a held button wherever the pointer is (CDXC:GhostexCapture 2026-10-24 on `drag_tracker`
/// in ghostex_capture/icon_window.rs).
fn drag_tracker(app: WeakEntity<GhostexGpuiApp>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture
                    && event.pressed_button == Some(MouseButton::Left)
                {
                    let _ = app.update(cx, |app, cx| app.hey_ghostex_tab_dragged(cx));
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

fn words(text: impl Into<SharedString>, title: bool, color: Hsla) -> gpui::Div {
    div()
        .text_size(px(TEXT))
        .line_height(px(16.0))
        .font(font(title))
        .text_color(color)
        .child(text.into())
}

impl Render for TabView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(owner) = self.app.upgrade() else {
            return div().into_any_element();
        };
        let c = Colors::now();
        let app = owner.read(cx);
        let own = app.hey_ghostex_tab_window();
        let hey = &app.hey_ghostex;
        let left = hey.tab.on_left;
        let (open, moves) = hey.tab.open_now();
        if moves {
            window.request_animation_frame();
        }
        let pill = app.hey_ghostex_pill(open, cx);
        let extent = pill.size;
        let whole = app.hey_ghostex_pill(1.0, cx).size;
        let clicked = app.hey_ghostex_pill(if hey.tab.wide { 1.0 } else { 0.0 }, cx);
        if hey.tab.away {
            return div().into_any_element();
        }
        let radius = px(RADIUS);
        let round = |flat: bool| if flat { px(0.0) } else { radius };
        let radii = Corners {
            top_left: round(left),
            bottom_left: round(left),
            top_right: round(!left),
            bottom_right: round(!left),
        };
        let backdrop = hey
            .tab
            .glass
            .as_ref()
            .filter(|_| window_glass_active())
            .and_then(|glass| glass.behind(c.over_picture, radii, c.light));

        let note = hey.tab.note;
        let off = note || hey.saved.paused || hey.problem.is_some();
        let microphone = gpui::svg()
            .path(if off {
                "titlebar/microphone-off.svg"
            } else {
                "titlebar/microphone.svg"
            })
            .size(px(MICROPHONE))
            .text_color(if hey.checking {
                rgb(INK).into()
            } else if off {
                c.faint
            } else {
                c.body
            });
        let microphone = div()
            .flex()
            .flex_none()
            .w(px(WIDE))
            .map(|place| {
                if left {
                    place.justify_start().pl(px(TO_EDGE))
                } else {
                    place.justify_end().pr(px(TO_EDGE))
                }
            })
            .child(microphone);

        let inside: Option<AnyElement> = (open > 0.0).then(|| {
            let says = app.hey_ghostex_says();
            let button = if note {
                self.button(
                    "hey-ghostex-undo",
                    "Undo",
                    GhostexGpuiApp::undo_hey_ghostex_off,
                    &c,
                )
                .w(px(UNDO))
                .bg(c.hover)
                .child(words("Undo", true, c.strong))
            } else {
                let hovering = self.app.clone();
                self.button(
                    "hey-ghostex-close",
                    "Turn off Hey Ghostex",
                    GhostexGpuiApp::turn_off_hey_ghostex,
                    &c,
                )
                .w(px(CLOSE))
                .on_hover(move |hovered, _, cx| {
                    let hovered = *hovered;
                    let _ =
                        hovering.update(cx, |app, cx| app.hey_ghostex_close_hovered(hovered, cx));
                })
                .child(
                    gpui::svg()
                        .path("titlebar/x.svg")
                        .size(px(14.0))
                        .text_color(c.muted),
                )
            };
            let start = (!note).then(|| {
                self.button(
                    "hey-ghostex-start",
                    "Start Hey Ghostex",
                    GhostexGpuiApp::type_to_hey_ghostex,
                    &c,
                )
                .w(px(START))
                .gap(px(5.0))
                .bg(c.hover)
                .child(
                    gpui::svg()
                        .path("titlebar/microphone.svg")
                        .size(px(13.0))
                        .text_color(c.strong),
                )
                .child(words("Start", true, c.strong))
            });
            let text = div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .max_h(px(32.0))
                .overflow_hidden()
                .map(|text| match says.detail {
                    Some(detail) => text
                        .child(words(says.title, true, c.strong).truncate())
                        .child(words(detail, false, c.muted).truncate()),
                    None => text.child(words(says.title, true, c.strong)),
                });
            div()
                .absolute()
                .top_0()
                .h(whole.height)
                .mt(-(whole.height - extent.height) / 2.0)
                .w(whole.width - px(WIDE))
                .map(|row| {
                    if left {
                        row.left(px(WIDE)).flex_row_reverse().pr(px(8.0))
                    } else {
                        row.right(px(WIDE)).pl(px(8.0))
                    }
                })
                .flex()
                .items_center()
                .gap(px(GAP))
                .opacity(open)
                .child(button)
                .child(app_icon(LOGO).when(off, |logo| logo.opacity(0.55)))
                .child(text)
                .children(start)
                .into_any_element()
        });

        let call = |act: Act| {
            let app = self.app.clone();
            move |cx: &mut gpui::App| {
                let _ = app.update(cx, |app, cx| act(app, cx));
            }
        };
        let pressed = call(|app, _| app.hey_ghostex_tab_pressed());
        let released = call(GhostexGpuiApp::hey_ghostex_tab_released);
        let released_away = call(GhostexGpuiApp::hey_ghostex_tab_released);
        let hovering = self.app.clone();
        let white = |most: f32| gpui::white().opacity(most);
        let tab = div()
            .id("hey-ghostex-tab")
            .absolute()
            .left(pill.origin.x)
            .top(pill.origin.y)
            .w(extent.width)
            .h(extent.height)
            .flex()
            .items_center()
            .map(|tab| {
                if left {
                    tab.justify_start()
                } else {
                    tab.justify_end()
                }
            })
            .overflow_hidden()
            .rounded_tl(radii.top_left)
            .rounded_bl(radii.bottom_left)
            .rounded_tr(radii.top_right)
            .rounded_br(radii.bottom_right)
            .when(!note, |tab| tab.cursor_pointer())
            .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _, cx| {
                pressed(cx)
            })
            .on_mouse_up(MouseButton::Left, move |_: &MouseUpEvent, _, cx| {
                released(cx)
            })
            .on_mouse_up_out(MouseButton::Left, move |_: &MouseUpEvent, _, cx| {
                released_away(cx)
            })
            .on_hover(move |hovered, _, cx| {
                let hovered = *hovered;
                let _ = hovering.update(cx, |app, cx| app.hey_ghostex_tab_hovered(hovered, cx));
            })
            .map(|tab| match backdrop {
                Some(backdrop) => tab.bg(c.fill.opacity(1.0)).child(backdrop),
                None => tab.bg(c.fill),
            })
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_tl(radii.top_left)
                    .rounded_bl(radii.bottom_left)
                    .rounded_tr(radii.top_right)
                    .rounded_br(radii.bottom_right)
                    .bg(linear_gradient(
                        180.0,
                        linear_color_stop(white(c.sheen), 0.0),
                        linear_color_stop(white(c.sheen / 6.0), 0.55),
                    ))
                    .border_1()
                    .border_color(c.edge)
                    .map(|edge| {
                        if left {
                            edge.border_l_0()
                        } else {
                            edge.border_r_0()
                        }
                    }),
            )
            .child(drag_tracker(self.app.clone()))
            .children(inside)
            .child(microphone);
        self.blur(pill, left, window);
        self.takes_clicks(clicked, left, own, cx);
        div().size_full().relative().child(tab).into_any_element()
    }
}
