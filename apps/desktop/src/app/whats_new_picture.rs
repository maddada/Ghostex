//! A What's New picture made big, over the whole main window: the arrows and arrow keys go through
//! them, and Escape, a click or the X closes it.
//!
//! CDXC:Updates 2026-12-30 SEE-ALSO:
//! It looks like the chat's and Files' picture viewers (app/native_chat/image_viewer/, app/native_docs/picture_viewer.rs), which show a chat's or a project's own files with buttons to copy and download them. These pictures are part of Ghostex and have words of their own, so it has neither.

use crate::app::core::GhostexGpuiApp;
use crate::app::native_chat::appearance::ChatAppearance;
use crate::app::window::native_modal_kit::PressExt as _;
use crate::app::window::release_notice::{BigPicture, caption, count};
use crate::prelude::*;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, ObjectFit, ParentElement as _, Render, StatefulInteractiveElement as _,
    Styled as _, StyledImage as _, WeakEntity, Window, WindowBounds, WindowHandle, WindowOptions,
    div, img, point, px, svg,
};
use gpui_component::Root;

const ARROW: f32 = 44.0;
/// Room for the arrows at the sides, the X above and the words below.
const SIDE: f32 = 76.0;
const ABOVE: f32 = 56.0;

/// A picture that is big now, and where it is drawn.
pub(crate) enum ShownBig {
    /// Over What's New, in the main window.
    InWindow,
    /// In a window of its own, over the update window.
    OwnWindow(WindowHandle<Root>),
}

pub(crate) struct WhatsNewPictureWindow {
    app: WeakEntity<GhostexGpuiApp>,
    in_window: bool,
    pictures: Vec<BigPicture>,
    index: usize,
    focus: FocusHandle,
}

impl GhostexGpuiApp {
    pub(super) fn open_whats_new_picture(
        &mut self,
        pictures: Vec<BigPicture>,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(main) = self.main_window_handle else {
            return;
        };
        self.close_whats_new_picture(cx);
        if let Some(modal) = &self.in_window_modal {
            let (app, frame) = (cx.weak_entity(), modal.frame.clone());
            self.whats_new_picture = Some(ShownBig::InWindow);
            cx.defer(move |cx| {
                let _ = main.update(cx, |_, window, cx| {
                    let focus = cx.focus_handle();
                    let view = cx.new(|_| WhatsNewPictureWindow {
                        app,
                        in_window: true,
                        pictures,
                        index,
                        focus: focus.clone(),
                    });
                    frame.update(cx, |frame, cx| {
                        frame.lay_over(view.into(), focus, window, cx)
                    });
                });
            });
            return;
        }
        let parent = self.parent_ns_view;
        let glass = crate::app::helpers::window_glass_active();
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let place = main.update(cx, |_, window, cx| {
                let titlebar = window.bounds().size.height - window.viewport_size().height;
                let origin = window.bounds().origin + point(px(0.0), titlebar.max(px(0.0)));
                (
                    gpui::Bounds::new(origin, window.viewport_size()),
                    crate::app::window::popup_frame::PopupOwner::of(window, cx),
                )
            });
            let Ok((bounds, owner)) = place else {
                return;
            };
            let options = WindowOptions {
                kind: crate::app::window::popup_frame::child_window_kind(),
                window_decorations: crate::app::window::popup_frame::child_window_decorations(),
                #[cfg(target_os = "linux")]
                x11_parent: Some(main),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                display_id: owner.display_for(bounds, cx),
                app_id: crate::gpui_platform_window_app_id(),
                icon: crate::gpui_platform_window_icon(),
                focus: crate::app::window_activation::may_take_keyboard(cx),
                show: true,
                is_resizable: false,
                is_minimizable: false,
                is_movable: false,
                titlebar: None,
                window_background: if glass {
                    gpui::WindowBackgroundAppearance::Blurred
                } else {
                    gpui::WindowBackgroundAppearance::Transparent
                },
                ..Default::default()
            };
            let weak = app.clone();
            let opened = cx.open_window(options, move |window, cx| {
                crate::app::window::popup_frame::strip_gpui_popup_window_frame(window);
                if glass {
                    crate::app::helpers::apply_frosted_menu_blur(window);
                }
                crate::app::window::attach_gpui_app_modal_window_to_main_window(window, parent);
                #[cfg(target_os = "windows")]
                crate::app::window::own_gpui_dialog_window(window, parent, cx);
                let view = cx.new(|cx| {
                    let focus = cx.focus_handle();
                    focus.focus(window, cx);
                    crate::app::window_activation::activate_window_if_frontmost(
                        window,
                        cx,
                        "What's New picture",
                    );
                    WhatsNewPictureWindow {
                        app: weak,
                        in_window: false,
                        pictures,
                        index,
                        focus,
                    }
                });
                cx.new(|cx| {
                    Root::new(view, window, cx)
                        .bordered(false)
                        .bg(gpui::transparent_black())
                })
            });
            if let Ok(handle) = opened {
                let _ = app.update(cx, |app, _| {
                    app.whats_new_picture = Some(ShownBig::OwnWindow(handle))
                });
            }
        });
    }

    /// Closes it and gives the keyboard back to the dialog under it.
    pub(super) fn close_whats_new_picture(&mut self, cx: &mut Context<Self>) {
        let handle = match self.whats_new_picture.take() {
            Some(ShownBig::OwnWindow(handle)) => handle,
            Some(ShownBig::InWindow) => {
                let frame = self.in_window_modal.as_ref().map(|it| it.frame.clone());
                if let (Some(main), Some(frame)) = (self.main_window_handle, frame) {
                    cx.defer(move |cx| {
                        let _ = main.update(cx, |_, window, cx| {
                            frame.update(cx, |frame, cx| frame.take_over_away(window, cx));
                        });
                    });
                }
                return;
            }
            None => return,
        };
        let under: Option<WindowHandle<Root>> =
            self.native_app_modal.as_ref().map(|modal| modal.window);
        cx.defer(move |cx| {
            let was_frontmost = crate::app::window_activation::may_take_keyboard(cx);
            let _ = handle.update(cx, |_, window, _| window.remove_window());
            if let Some(under) = under {
                let _ = under.update(cx, |_, window, _| {
                    crate::app::window_activation::activate_window_if_allowed(
                        window,
                        was_frontmost,
                        "What's New picture closed",
                    );
                });
            }
        });
    }
}

impl WhatsNewPictureWindow {
    fn close(&mut self, cx: &mut Context<Self>) {
        let _ = self
            .app
            .update(cx, |app, cx| app.close_whats_new_picture(cx));
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let next = (self.index as isize + by).rem_euclid(self.pictures.len() as isize);
        self.index = next as usize;
        cx.notify();
    }

    /// A round button over the dimmed app; a press on it does not close the picture.
    fn round_button(
        &self,
        id: &'static str,
        (icon, icon_size): (&'static str, f32),
        label: &'static str,
        size: f32,
        p: &ChatAppearance,
        press: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let glass = crate::app::helpers::window_glass_active();
        let ink = crate::app::helpers::titlebar_popup_menu_foreground();
        let surface = crate::app::native_sidebar::link_chips::in_window_bubble(glass).fill;
        let hovered = surface.blend(ink.opacity(0.1));
        div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(ghostex_i18n::tr(label).to_string())
            .occlude()
            .size(px(size))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(surface)
            .when(p.light, |this| this.border_1().border_color(p.border))
            .cursor_pointer()
            .hover(move |this| this.bg(hovered))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_press(cx, move |this, _, cx| press(this, cx))
            .child(svg().path(icon).size(px(icon_size)).text_color(ink))
            .into_any_element()
    }
}

impl Render for WhatsNewPictureWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = ChatAppearance::current(&serde_json::Value::Null);
        let picture = self.pictures[self.index].clone();
        // The main window keeps its name.
        if !self.in_window {
            crate::app::window::window_name::name_window(window, &picture.about.title, cx);
        }
        if window.focused(cx).is_none() {
            self.focus.focus(window, cx);
        }
        // As in the chat's viewer (CDXC:Theming 2026-11-20 in helpers/chrome_palette.rs), but
        // darker: words stand on it.
        let (ground, dark) = if crate::app::helpers::window_glass_active() {
            (p.background, 0.8)
        } else {
            (gpui::black(), 0.88)
        };
        let dim = ground.opacity(dark);
        let ink = if crate::app::helpers::window_glass_active() {
            p.foreground
        } else {
            gpui::white()
        };
        let many = self.pictures.len() > 1;
        let side = |left: bool, button: AnyElement| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .map(|this| match left {
                    true => this.left(px(16.0)),
                    false => this.right(px(16.0)),
                })
                .flex()
                .items_center()
                .child(button)
        };
        let arrows = many.then(|| {
            let back = self.round_button(
                "whats-new-big-previous",
                ("titlebar/chevron-left.svg", 22.0),
                "Previous picture",
                ARROW,
                &p,
                |this, cx| this.step(-1, cx),
                cx,
            );
            let on = self.round_button(
                "whats-new-big-next",
                ("titlebar/chevron-right.svg", 22.0),
                "Next picture",
                ARROW,
                &p,
                |this, cx| this.step(1, cx),
                cx,
            );
            [side(true, back), side(false, on)]
        });
        let close = self.round_button(
            "whats-new-big-close",
            ("titlebar/x.svg", 18.0),
            "Close",
            32.0,
            &p,
            |this, cx| this.close(cx),
            cx,
        );
        let left = crate::app::window::round_close_button::close_buttons_on_left();
        div()
            .size_full()
            .relative()
            .track_focus(&self.focus)
            .font_family(p.font.clone())
            .flex()
            .flex_col()
            .bg(dim)
            .cursor(gpui::CursorStyle::ZoomOut)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close(cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| this.close(cx)),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                match event.keystroke.key.as_str() {
                    "escape" | "enter" | "space" => this.close(cx),
                    "left" => this.step(-1, cx),
                    "right" => this.step(1, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .mx(px(SIDE))
                    .mt(px(ABOVE))
                    .child(
                        // Placed, not laid out: in the column its height followed its width, and
                        // a wide window cut off the bottom.
                        img(picture.image.clone())
                            .absolute()
                            .inset_0()
                            .size_full()
                            .object_fit(ObjectFit::ScaleDown),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .w_full()
                    .px(px(SIDE))
                    .pt(px(10.0))
                    .pb(px(14.0))
                    .flex()
                    .justify_center()
                    .child(
                        // On a ground of its own: the app shows through the dark around it.
                        div()
                            .min_w_0()
                            .flex()
                            .gap(px(14.0))
                            .px(px(14.0))
                            .py(px(6.0))
                            .rounded(px(10.0))
                            .bg(ground.opacity(0.8))
                            .text_size(px(14.0))
                            .line_height(px(20.0))
                            .text_color(ink)
                            .child(
                                div()
                                    .min_w_0()
                                    .child(caption(&picture.about, ink.opacity(0.75))),
                            )
                            .when(many, |this| {
                                this.child(
                                    div()
                                        .flex_shrink_0()
                                        .text_color(ink.opacity(0.75))
                                        .child(count(self.index, self.pictures.len())),
                                )
                            }),
                    ),
            )
            .children(arrows.into_iter().flatten())
            .child(
                div()
                    .absolute()
                    .top(px(12.0))
                    .map(|this| match left {
                        true => this.left(px(12.0)),
                        false => this.right(px(12.0)),
                    })
                    .child(close),
            )
    }
}
