//! What stands around a picture opened large when there is more than one: small pictures at the
//! bottom, an arrow at each side and "3 / 6" at the top.
//!
//! CDXC:SessionChat 2026-12-30 DECISION:
//! User: "always show the arrows when i move my mouse even on the bigger preview (go away when i stop moving my mouse after 3s there too, do this everywhere in ghostex not just here)", "in the big preview wish i got the thumbnails at the bottom always in ghostex everywhere not just here so i can go between stuff", "i want swipe with touchpage and grab and drag also" and "i want 1 consistent image gallery takeover ux in ghostex basically in html here in live page and in gpui". Supersedes the 2026-10-22 decision that an arrow shows only while the pointer is near its side. The swipe and the drag are the stage's (pan.rs).
//! SEE-ALSO: apps/desktop/src/app/window/visual_page_modal/page_script.js (the same in a Live page; a change to one belongs in both), apps/mobile/app/src/chat/native/cards/ImageViewer.tsx.

use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Animation, AnimationExt as _, AnyElement, Context, DispatchPhase, Img, InteractiveElement as _,
    IntoElement as _, MouseButton, MouseMoveEvent, ParentElement as _, Pixels, Point, ScrollHandle,
    Size, StatefulInteractiveElement as _, Styled as _, StyledImage as _, Task, canvas, div, point,
    px, svg,
};
use web_time::Instant;

use super::super::appearance::ChatAppearance;
use crate::app::native_chat::cursor::ChatCursor as _;

/// The arrows go this long after the pointer stopped.
const ARROWS_FOR: Duration = Duration::from_secs(3);
const ARROW_SIZE: f32 = 44.0;
const ARROW_INSET: f32 = 16.0;
const ARROW_FADE: Duration = Duration::from_millis(160);

/// CDXC:SessionChat 2026-12-30 DECISION:
/// User (Q3973): "Why is the background so transparent? Please make it super dark. It should be a little bit transparent, but should be black and very dark, so I can just focus on the image and the thumbnails below." Shared by the chat viewer, the Files/Library viewer, and Live pages (`page_script.js`), superseding the 2026-11-20 glass veil for the picture viewer so the backdrop stays near-black even under window glass.
pub(crate) const BACKDROP_OPACITY: f32 = 0.92;

/// A small picture's size.
pub(crate) const SMALL: (f32, f32) = (76.0, 52.0);

/// `picture` cropped and shrunk to `SMALL`, for the background; `None` for shapes (SVG), which are
/// drawn as they are, and what can't be read.
pub(crate) fn small_of(picture: &gpui::Image) -> Option<gpui::RenderImage> {
    let device = |side: f32| (side * 2.0) as u32;
    super::super::images::build_thumbnail(picture, device(SMALL.0), device(SMALL.1))
}

const SMALL_GAP: f32 = 8.0;
const SMALL_RADIUS: f32 = 9.0;
/// The ring around the shown one, and the room for it around the row.
const RING: f32 = 2.0;
const STRIP_PAD: f32 = 3.0;
const STRIP_BOTTOM: f32 = 14.0;
/// What the small pictures take of the window's height, with air above them.
pub(crate) const STRIP_ROOM: f32 = SMALL.1 + 2.0 * STRIP_PAD + STRIP_BOTTOM + 12.0;

pub(crate) struct Gallery {
    /// The viewer's size as last drawn.
    window: Size<Pixels>,
    pointer: Option<Point<Pixels>>,
    moved: Instant,
    arrows: Arrows,
    /// Names the arrows' fades, so each one runs from its start.
    generation: u64,
    hiding: Option<Task<()>>,
    scroll: ScrollHandle,
    /// The picture the row was last scrolled to, and the row's width then.
    scrolled_to: Option<(usize, Pixels)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Arrows {
    Gone,
    Shown,
    Fading,
}

impl Default for Gallery {
    fn default() -> Self {
        Self {
            window: Size::default(),
            pointer: None,
            moved: Instant::now(),
            arrows: Arrows::Gone,
            generation: 0,
            hiding: None,
            scroll: ScrollHandle::new(),
            scrolled_to: None,
        }
    }
}

/// Whether a press or a wheel at `at` is the small pictures' own.
pub(crate) fn over_strip(at: Point<Pixels>, window: Size<Pixels>, count: usize) -> bool {
    if count < 2 {
        return false;
    }
    let width = strip_width(count, window.width);
    let left = (window.width - width) / 2.0;
    let top = window.height - px(STRIP_BOTTOM + SMALL.1 + 2.0 * STRIP_PAD);
    at.x >= left && at.x < left + width && at.y >= top && at.y < window.height - px(STRIP_BOTTOM)
}

fn row_width(count: usize) -> Pixels {
    px(count as f32 * (SMALL.0 + SMALL_GAP) - SMALL_GAP + 2.0 * STRIP_PAD)
}

fn strip_width(count: usize, window: Pixels) -> Pixels {
    row_width(count).min((window - px(32.0)).max(px(0.0)))
}

impl Gallery {
    /// Whether the pointer lies on an arrow, which then stays: it is about to be clicked.
    fn on_arrow(&self) -> bool {
        let Some(at) = self.pointer else {
            return false;
        };
        let across = f32::from(at.x).min(f32::from(self.window.width - at.x));
        let from_middle = f32::from(at.y - self.window.height / 2.0).abs();
        (ARROW_INSET..ARROW_INSET + ARROW_SIZE).contains(&across) && from_middle < ARROW_SIZE / 2.0
    }

    fn pointer_moved<T: 'static>(
        &mut self,
        at: Point<Pixels>,
        of: fn(&mut T) -> &mut Self,
        cx: &mut Context<T>,
    ) {
        // The platform also reports a pointer that stands still.
        let first = self.pointer.is_none();
        if self.pointer.replace(at) == Some(at) || first {
            return;
        }
        self.moved = Instant::now();
        if self.arrows != Arrows::Shown {
            self.arrows = Arrows::Shown;
            self.generation += 1;
            cx.notify();
        }
        if self.hiding.is_some() {
            return;
        }
        self.hiding = Some(cx.spawn(async move |this, cx| {
            let mut wait = ARROWS_FOR;
            loop {
                cx.background_executor().timer(wait).await;
                let next = this.update(cx, |this, cx| {
                    let gallery = of(this);
                    if gallery.arrows == Arrows::Fading {
                        gallery.arrows = Arrows::Gone;
                        gallery.hiding = None;
                        cx.notify();
                        return None;
                    }
                    let still = gallery.moved.elapsed();
                    if still < ARROWS_FOR {
                        return Some(ARROWS_FOR - still);
                    }
                    if gallery.on_arrow() {
                        return Some(ARROWS_FOR);
                    }
                    gallery.arrows = Arrows::Fading;
                    gallery.generation += 1;
                    cx.notify();
                    Some(ARROW_FADE)
                });
                match next {
                    Ok(Some(next)) => wait = next,
                    _ => return,
                }
            }
        }));
    }

    /// Scrolls the row so that the shown picture is in its middle, once per picture.
    fn follow(&mut self, index: usize, count: usize, width: Pixels) {
        if self.scrolled_to.replace((index, width)) == Some((index, width)) {
            return;
        }
        let middle = px(STRIP_PAD + index as f32 * (SMALL.0 + SMALL_GAP) + SMALL.0 / 2.0);
        let furthest = row_width(count) - width;
        let left = (middle - width / 2.0).clamp(px(0.0), furthest.max(px(0.0)));
        self.scroll.set_offset(point(-left, px(0.0)));
    }

    /// Everything around the picture, nothing for a single one. `small` is a picture cropped to
    /// `SMALL`, once it is there; only those in sight are asked for. `go` shows another one.
    pub(crate) fn draw<T: 'static>(
        &mut self,
        index: usize,
        count: usize,
        window: Size<Pixels>,
        p: &ChatAppearance,
        small: impl Fn(usize, &mut Context<T>) -> Option<Img>,
        of: fn(&mut T) -> &mut Self,
        go: fn(&mut T, usize, &mut Context<T>),
        cx: &mut Context<T>,
    ) -> Option<AnyElement> {
        if count < 2 {
            return None;
        }
        self.window = window;
        let ink = crate::app::helpers::titlebar_popup_menu_foreground();
        // The sidebar tooltip bubble's fill: these float over the picture (CDXC:Tooltips 2026-10-25
        // on `in_window_bubble`). Under glass, the lifted work area colour (CDXC:Theming 2026-11-20).
        let surface = crate::app::native_sidebar::link_chips::in_window_bubble(p.window_glass).fill;
        let surface_hover = surface.blend(ink.opacity(0.1));
        let view = cx.weak_entity();
        // A canvas registers no hitbox, so it hears every move without taking input from anything.
        let listener = canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = view.update(cx, |this, cx| {
                            of(this).pointer_moved(event.position, of, cx)
                        });
                    }
                });
            },
        )
        .absolute()
        .size_full();

        let arrow = |delta: isize| {
            let (id, label, icon) = if delta < 0 {
                (
                    "chat-image-previous",
                    "Previous image (←)",
                    "titlebar/chevron-left.svg",
                )
            } else {
                (
                    "chat-image-next",
                    "Next image (→)",
                    "titlebar/chevron-right.svg",
                )
            };
            // Nothing to step to past either end, so that side shows no arrow at all.
            let to = index.checked_add_signed(delta).filter(|to| *to < count)?;
            let showing = match self.arrows {
                Arrows::Gone => return None,
                Arrows::Shown => true,
                Arrows::Fading => false,
            };
            let button = div()
                .id(id)
                .role(gpui::Role::Button)
                .aria_label(label)
                .size(px(ARROW_SIZE))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(surface)
                .when(p.light, |this| this.border_1().border_color(p.border))
                .chat_cursor_pointer()
                .hover(move |style| style.bg(surface_hover))
                .tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(label).build(window, cx)
                })
                // A click beside it closes the viewer; the arrow keeps it.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _, _, cx| cx.stop_propagation()),
                )
                .on_click(cx.listener(move |this, _, _, cx| go(this, to, cx)))
                .child(svg().path(icon).size(px(22.0)).text_color(ink));
            // A plain column takes no input, so only the button itself is in the way.
            Some(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .when(delta < 0, |this| this.left(px(ARROW_INSET)))
                    .when(delta > 0, |this| this.right(px(ARROW_INSET)))
                    .flex()
                    .items_center()
                    .child(button.with_animation(
                        (
                            if showing {
                                "chat-image-arrow-in"
                            } else {
                                "chat-image-arrow-out"
                            },
                            self.generation,
                        ),
                        Animation::new(ARROW_FADE).with_easing(gpui::ease_out_quint()),
                        move |button, delta| {
                            button.opacity(if showing { delta } else { 1.0 - delta })
                        },
                    )),
            )
        };
        let arrows = [arrow(-1), arrow(1)];

        let counter = div()
            .absolute()
            .top(px(16.0))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .px(px(10.0))
                    .py(px(3.0))
                    .rounded_full()
                    .bg(surface)
                    .when(p.light, |this| this.border_1().border_color(p.border))
                    .text_size(px(12.0))
                    .text_color(ink)
                    .child(format!("{} / {count}", index + 1)),
            );

        let width = strip_width(count, window.width);
        self.follow(index, count, width);
        // The backdrop is near-black in both themes and under glass (`BACKDROP_OPACITY`).
        let ring = gpui::white();
        let stride = SMALL.0 + SMALL_GAP;
        // A chat can hold hundreds of pictures: only those in sight are read and drawn.
        let first = (f32::from(-self.scroll.offset().x) / stride)
            .floor()
            .max(0.0) as usize;
        let last = (first + (f32::from(width) / stride).ceil() as usize + 1).min(count);
        let row = div()
            .relative()
            .flex_shrink_0()
            .w(row_width(count))
            .h(px(SMALL.1 + 2.0 * STRIP_PAD))
            .children((first..last).map(|at| {
                let shown = at == index;
                div()
                    .absolute()
                    .left(px(STRIP_PAD + at as f32 * stride - RING))
                    .top(px(STRIP_PAD - RING))
                    .w(px(SMALL.0 + 2.0 * RING))
                    .h(px(SMALL.1 + 2.0 * RING))
                    .rounded(px(SMALL_RADIUS + RING))
                    .border(px(RING))
                    .border_color(if shown {
                        ring
                    } else {
                        gpui::transparent_black()
                    })
                    .child(
                        div()
                            .id(("chat-image-small", at))
                            .role(gpui::Role::Button)
                            .aria_label(format!("Image {} of {count}", at + 1))
                            .size_full()
                            .rounded(px(SMALL_RADIUS))
                            .overflow_hidden()
                            .bg(gpui::hsla(0.0, 0.0, 0.5, 0.35))
                            .chat_cursor_pointer()
                            .when(!shown, |this| {
                                this.opacity(0.62).hover(|style| style.opacity(0.9))
                            })
                            .children(small(at, cx).map(|picture| {
                                picture
                                    .size_full()
                                    .rounded(px(SMALL_RADIUS))
                                    .object_fit(gpui::ObjectFit::Cover)
                            }))
                            .on_click(cx.listener(move |this, _, _, cx| go(this, at, cx))),
                    )
            }));
        let strip = div()
            .id("chat-image-strip")
            .absolute()
            .bottom(px(STRIP_BOTTOM))
            .left((window.width - width) / 2.0)
            .w(width)
            .h(px(SMALL.1 + 2.0 * STRIP_PAD))
            .overflow_x_scroll()
            .track_scroll(&self.scroll)
            // A press between two of them doesn't close the viewer.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .child(row);

        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(listener)
                .child(counter)
                .child(strip)
                .children(arrows.into_iter().flatten())
                .into_any_element(),
        )
    }
}
