//! The frame of an app dialog that draws inside the main window: the window under it dimmed, the
//! dialog in the middle on the cards' background, and the round close button on its corner.
//!
//! CDXC:AppModal 2027-01-01 DECISION:
//! User, of What's New: "i want this what's new thing ALWAYS centered on main window and not movable at all and not resizable and should be like part of main window not a different window". It is the first app dialog to move inside, as the floating-windows survey decided for all of them (2026-11-29, Q230 "inside"; `ai/ui-rules.md`, Anything that floats). The others keep a window of their own (modal_window_frame.rs) until the user says so for each.
//!
//! SEE-ALSO: app/in_window_modal_lifecycle.rs (opens, draws and closes it), element/page_cover.rs (how web pages step aside for it).

use super::native_modal_kit::*;
use crate::app::helpers::{CardGlass, CardPlace, FrozenGlass, card_glass, glass_veil};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyView, App, Context, DispatchPhase, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, MouseButton, MouseExitEvent, MouseMoveEvent, ParentElement as _, Pixels, Render,
    Size, Styled as _, Window, canvas, div, px, size,
};
use std::rc::Rc;

/// Kept free between the dialog and the window's edges.
const MARGIN: f32 = 20.0;

type TakeRoom = Rc<dyn Fn(Size<Pixels>, &mut App) -> (Pixels, Option<Pixels>)>;

pub(crate) struct InWindowModalFrame {
    content: AnyView,
    take_room: TakeRoom,
    dismiss: Rc<dyn Fn(&mut Window, &mut App)>,
    shows_corner_close: Rc<dyn Fn(&App) -> bool>,
    palette: ModalPalette,
    /// The window under the dialog, blurred as it opened (helpers/frozen_glass.rs).
    frozen: Option<FrozenGlass>,
    /// Everything here; a press beside the dialog leaves the keyboard where it was.
    layer: FocusHandle,
    /// What the dialog gave the keyboard when it opened.
    content_focus: Option<FocusHandle>,
    /// Drawn over the dialog and the whole window, with the keyboard.
    over: Option<(AnyView, FocusHandle)>,
    drawn: bool,
    /// The pointer is over the dialog's top, or on the close button.
    pointer_near: bool,
    fade: ModalCornerCloseFade,
}

impl InWindowModalFrame {
    /// `content` has just been made and has given itself the keyboard.
    pub(crate) fn new<V: InWindowModal>(
        content: Entity<V>,
        palette: ModalPalette,
        frozen: Option<FrozenGlass>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (sized, dismissed, closes) = (content.clone(), content.clone(), content.clone());
        Self {
            content: content.into(),
            take_room: Rc::new(move |room, cx| sized.update(cx, |modal, _| modal.take_room(room))),
            dismiss: Rc::new(move |window, cx| {
                dismissed.update(cx, |modal, cx| modal.close_from_corner(window, cx));
            }),
            shows_corner_close: Rc::new(move |cx| closes.read(cx).shows_corner_close(cx)),
            palette,
            frozen,
            layer: cx.focus_handle(),
            content_focus: window.focused(cx),
            over: None,
            drawn: false,
            pointer_near: false,
            fade: ModalCornerCloseFade::default(),
        }
    }

    /// Draws `view` over the dialog and the whole window; `focus` is its keyboard.
    pub(crate) fn lay_over(
        &mut self,
        view: AnyView,
        focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        focus.focus(window, cx);
        self.over = Some((view, focus));
        cx.notify();
    }

    /// Takes what was laid over the dialog away; the dialog has the keyboard again.
    pub(crate) fn take_over_away(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.over.take().is_some() {
            if let Some(focus) = &self.content_focus {
                focus.focus(window, cx);
            }
            cx.notify();
        }
    }

    /// Lets go of the blurred picture's texture, which the main window holds.
    pub(crate) fn forget_glass(&mut self, cx: &mut App) {
        if let Some(frozen) = self.frozen.take() {
            frozen.forget(cx);
        }
    }

    /// CDXC:FocusRouting 2027-01-01 WHY:
    /// A dialog in a window of its own had the keyboard to itself. In the main window a chat that finishes loading or a page that opens under the dialog can take it, and Escape then never reached the dialog, so it takes the keyboard back with the next frame.
    fn keep_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Until it is drawn once, the window doesn't know what is inside the dialog.
        if !std::mem::replace(&mut self.drawn, true) || !window.is_window_active() {
            return;
        }
        let (within, back) = match &self.over {
            Some((_, focus)) => (focus, Some(focus)),
            None => (&self.layer, self.content_focus.as_ref()),
        };
        if !within.contains_focused(window, cx)
            && let Some(back) = back.cloned()
        {
            back.focus(window, cx);
        }
    }

    /// The round X on the dialog's corner, on the side every dialog has it.
    ///
    /// None on Hyprland, where no dialog has one (CDXC:AppModal 2026-11-14 in modal_window_frame.rs).
    fn corner_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        #[cfg(all(target_os = "linux", not(ghostex_web)))]
        if crate::linux_hyprland::running_on_hyprland() {
            return None;
        }
        if !(self.shows_corner_close)(cx) {
            return None;
        }
        self.fade.set(self.pointer_near, cx.reduce_motion());
        let opacity = self.fade.opacity(window);
        let outside = px(-MODAL_CORNER_CLOSE_SIZE / 2.0);
        let left = super::round_close_button::close_buttons_on_left();
        Some(
            modal_corner_close_button(
                &self.palette,
                "in-window-modal-corner-close",
                ModalCornerCloseFade::reveal(opacity),
                |this: &mut Self, window, cx| {
                    cx.stop_propagation();
                    (this.dismiss.clone())(window, cx);
                },
                cx,
            )
            .absolute()
            .top(outside)
            .map(|close| match left {
                true => close.left(outside),
                false => close.right(outside),
            })
            .size(px(MODAL_CORNER_CLOSE_SIZE))
            .opacity(opacity),
        )
    }

    /// Hears whether the pointer is over the dialog's top or on its corner, whatever is there.
    fn pointer_tracker(cx: &Context<Self>) -> impl IntoElement + use<> {
        let this = cx.weak_entity();
        let near = move |near: bool, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                if this.pointer_near != near {
                    this.pointer_near = near;
                    cx.notify();
                }
            });
        };
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let half = px(MODAL_CORNER_CLOSE_SIZE / 2.0);
                let band = gpui::Bounds::new(
                    bounds.origin - gpui::point(half, half),
                    size(
                        bounds.size.width + half * 2.0,
                        px(MODAL_CORNER_CLOSE_REVEAL_HEIGHT) + half,
                    ),
                );
                let moved = near.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        moved(band.contains(&event.position), cx);
                    }
                });
                window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        near(false, cx);
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }

    fn card(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let viewport = window.viewport_size();
        let side = |side: Pixels| (side - px(MARGIN * 2.0)).max(px(0.0));
        let room = size(side(viewport.width), side(viewport.height));
        let (width, height) = (self.take_room.clone())(room, cx);
        let close = self.corner_close(window, cx);
        let p = &self.palette;
        let radius = px(MODAL_RADIUS_SECTION);
        let glass = match crate::app::helpers::window_glass_active() {
            true => card_glass(
                self.frozen.as_ref(),
                hsla(p.solid_surface),
                radius,
                p.light,
                CardPlace::InWindow,
            ),
            false => CardGlass {
                fill: hsla(p.solid_surface),
                radius,
                backdrop: None,
            },
        };
        div()
            .relative()
            .flex_shrink_0()
            .w(width)
            .max_h(room.height)
            .when_some(height, |card, height| card.h(height))
            .rounded(glass.radius)
            .bg(glass.fill)
            .shadow_xl()
            .children(glass.backdrop)
            .child(self.content.clone())
            // The line every dialog has round it, which the system draws round a window.
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(glass.radius)
                    .border_1()
                    .border_color(hsla(p.window_border())),
            )
            .child(Self::pointer_tracker(cx))
            .children(close)
    }
}

impl Render for InWindowModalFrame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::app::actions::{CloseFocusedSurface, CloseFocusedSurfaceMenuOnly};
        use crate::app::render::window_drag_region::*;
        self.keep_keyboard(window, cx);
        let card = self.card(window, cx);
        let over = self.over.as_ref().map(|(view, _)| view.clone());
        div()
            .id("in-window-modal")
            .track_focus(&self.layer)
            .relative()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(glass_veil(gpui::black().opacity(0.3)))
            // The chat under the dialog must not close in its place (CDXC:AppModal 2026-12-13 in
            // modal_window_frame.rs).
            .on_action(cx.listener(|this, _: &CloseFocusedSurface, window, cx| {
                (this.dismiss.clone())(window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &CloseFocusedSurfaceMenuOnly, window, cx| {
                    (this.dismiss.clone())(window, cx);
                }),
            )
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_mouse_move(|event, window, _| handle_window_drag_move(event, window))
            .on_mouse_up(MouseButton::Left, |_, _, _| clear_window_drag_press())
            // The main window is still moved by its top, and the dialog with it.
            .child(window_drag_region(
                div()
                    .id("in-window-modal-drag")
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(MARGIN)),
            ))
            .child(card)
            .children(over.map(|view| div().absolute().inset_0().occlude().child(view)))
    }
}
