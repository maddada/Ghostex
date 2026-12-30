use super::super::images::ChatImageSource;
use super::super::{appearance::ChatAppearance, transcript::text};
use super::window::ImageViewerWindow;
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window, div, img, px, svg,
};
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};
use serde_json::Value;

/// React caps the fitted picture at 75% of the window height; the same cap keeps the toolbar clear.
pub(super) const FIT_HEIGHT: f32 = 0.75;
const FIT_WIDTH: f32 = 0.9;

/**
 * The picture's own pixel size, read from the header of the bytes the viewer already holds.
 *
 * GPUI has the decoded frame but does not hand it out, and the pixels are not wanted here anyway:
 * only the width and height decide the box the picture is painted in.
 */
pub(crate) fn header_size(picture: &gpui::Image) -> Option<gpui::Size<gpui::Pixels>> {
    let reader = image::ImageReader::new(std::io::Cursor::new(picture.bytes.as_slice()))
        .with_guessed_format()
        .ok()?;
    let (width, height) = reader.into_dimensions().ok()?;
    (width > 0 && height > 0).then(|| gpui::size(px(width as f32), px(height as f32)))
}

/**
 * The whole picture, capped at the window box and never enlarged past its own pixels, which is
 * what React's `max-height` and `max-width` caps do to an `<img>`. The box itself for a picture
 * nothing here can measure (vector bytes, an address still being fetched).
 */
pub(crate) fn fitted_size(
    natural: Option<gpui::Size<gpui::Pixels>>,
    viewport: gpui::Size<gpui::Pixels>,
) -> gpui::Size<gpui::Pixels> {
    let room = gpui::size(viewport.width * FIT_WIDTH, viewport.height * FIT_HEIGHT);
    let Some(natural) = natural else {
        return room;
    };
    let scale = (f32::from(room.width) / f32::from(natural.width))
        .min(f32::from(room.height) / f32::from(natural.height))
        .min(1.0);
    gpui::size(natural.width * scale, natural.height * scale)
}

/// CDXC:SessionChat 2026-12-30 DECISION:
/// User: the close button's tooltip names the other ways out (2026-09-28), shown below and to the left so it stays inside the overlay; since "clicking anywhere close it" that is any click. Right-clicking the picture opens its menu (actions.rs), and around it a right-click still closes the preview.
const IMAGE_VIEWER_CLOSE_TOOLTIP: &str = "Close (or click anywhere)";

impl super::window::ImageViewerRequest {
    pub(super) fn current(&self) -> &Value {
        &self.images[self.index.min(self.images.len().saturating_sub(1))]
    }
}

impl ImageViewerWindow {
    /// Shows another picture of the list.
    fn go(&mut self, index: usize, cx: &mut Context<Self>) {
        self.chat
            .update(cx, |chat, cx| chat.show_viewer_picture(index, cx));
    }

    /// One segment of React's joined image-actions ButtonGroup: Copy path, Save image, Copy image,
    /// each swapping its glyph for a tick once it has run.
    fn action_button(
        &self,
        id: &'static str,
        // Asked again when the tooltip opens: Download says Cancel Download while it runs.
        label: impl Fn() -> gpui::SharedString + 'static,
        icon: &'static str,
        done: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
        action: impl Fn(&mut ImageViewerWindow, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(label())
            .tab_index(0)
            .size(px(28.0))
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .chat_cursor_pointer()
            .hover(|style| style.bg(p.input))
            .focus_visible(|style| style.bg(p.input))
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(label()).build(window, cx)
            })
            .child(
                svg()
                    .path(if done { "titlebar/check.svg" } else { icon })
                    .size(px(15.0))
                    .text_color(crate::app::helpers::titlebar_popup_menu_foreground()),
            )
            .on_click(cx.listener(move |this, _, window, cx| action(this, window, cx)))
            .into_any_element()
    }

    /**
     * The picture's own pixel size, or `None` when nothing here can know it.
     *
     * CDXC:SessionChat 2026-09-20 WHY:
     * GPUI lays an `img` out at the natural size of its bytes and then clamps the width and the
     * height at `max_w`/`max_h` independently, so a picture shaped differently from the fitted box
     * keeps the leftover as empty element around the painting, which would zoom and drag along with
     * it. Measuring the picture here lets the element be exactly the picture.
     */
    fn natural_size(
        &mut self,
        source: &ChatImageSource,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> Option<gpui::Size<gpui::Pixels>> {
        match source {
            // Vector bytes have no pixel size of their own: GPUI draws them into whatever box they
            // are given, so the fitted box is the right one and there is nothing to measure.
            ChatImageSource::Bytes(picture) if picture.format != gpui::ImageFormat::Svg => {
                if let Some((id, measured)) = self.measured
                    && id == picture.id
                {
                    return measured;
                }
                let measured = header_size(picture);
                self.measured = Some((picture.id, measured));
                measured
            }
            // An address GPUI fetches itself: its decoded frame carries the size, and asking the
            // cache the `img` element reads (`use_render_image`) fetches nothing twice.
            ChatImageSource::Uri(url) => {
                let path = url.split(['?', '#']).next().unwrap_or(url);
                if path.to_ascii_lowercase().ends_with(".svg") {
                    return None;
                }
                let source = gpui::ImageSource::from(url.clone());
                if !matches!(source, gpui::ImageSource::Resource(_)) {
                    return None;
                }
                let data = source.use_render_image(window, cx)?.ok()?;
                let size = data.size(0);
                let (width, height) = (i32::from(size.width), i32::from(size.height));
                (width > 0 && height > 0).then(|| gpui::size(px(width as f32), px(height as f32)))
            }
            _ => None,
        }
    }
}

/// What the picture's window is called: its file, else what the message calls it.
fn picture_name(image: &Value) -> String {
    let path = [text(image, "copyPath"), text(image, "path")]
        .into_iter()
        .find(|path| !path.is_empty() && !path.starts_with("data:"));
    let named = path
        .map(|path| crate::app::window::window_name::file_name(&path).to_string())
        .into_iter()
        .chain([text(image, "label"), text(image, "alt")]);
    named
        .into_iter()
        .find(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "Picture".to_string())
}

impl Render for ImageViewerWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = self.chat.read(cx).snapshot.clone();
        let p = ChatAppearance::current(&snapshot);
        let Some((image, reset_zoom, completed, index, count)) = self.chat.update(cx, |chat, _| {
            let request = chat.image_viewer.request.as_mut()?;
            Some((
                request.current().clone(),
                std::mem::take(&mut request.reset_zoom),
                request.completed,
                request.index,
                request.images.len(),
            ))
        }) else {
            return div().size_full().into_any_element();
        };
        crate::app::window::window_name::name_window(window, &picture_name(&image), cx);
        // The overlay owns the window's keyboard: without a focused element Escape would reach
        // nothing, which is how a viewer can look stuck open.
        if window.focused(cx).is_none() {
            self.focus.focus(window, cx);
        }
        if index != self.shown_index || reset_zoom {
            self.shown_index = index;
            self.stage.reset();
        }
        self.stage.among(index, count);
        let copyable = !text(&image, "copyPath").is_empty();
        let markup = self.chat.read(cx).picture_markup_available();
        let source = self.chat.update(cx, |chat, cx| chat.chat_image(&image, cx));
        let failure = match &source {
            ChatImageSource::Unavailable(failure) => Some(failure.clone()),
            _ => None,
        };
        let viewport = window.viewport_size();
        let natural = self.natural_size(&source, window, cx);
        let zoomed = self.stage.zoomed();
        let picture = match source {
            ChatImageSource::Uri(url) => Some(img(url)),
            ChatImageSource::Bytes(bytes) => Some(img(bytes)),
            _ => None,
        };
        let has_picture = picture.is_some();
        let body = match picture {
            /*
            CDXC:SessionChat 2026-12-30 WHY:
            The open hand over a zoomed picture and the closed one while it is dragged (pan.rs) are
            the one place in the GPUI chat view that changes the cursor. The zoom cursors of the
            2026-09-20 and 2026-09-27 decisions went with the click that zoomed.
            SEE-ALSO: apps/desktop/src/app/native_chat/cursor.rs.
            */
            Some(picture) => {
                let framed = div()
                    .id("chat-image-viewer-picture")
                    .size_full()
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.show_picture_menu(event.position, copyable, zoomed, window, cx);
                        }),
                    );
                self.stage.draw(
                    viewport,
                    natural,
                    |size| {
                        let picture = picture
                            .w(size.width)
                            .h(size.height)
                            .object_fit(gpui::ObjectFit::Contain);
                        framed.child(picture).into_any_element()
                    },
                    |this: &mut Self| &mut this.stage,
                    Self::go,
                    |this, cx| this.chat.update(cx, |chat, cx| chat.close_image_viewer(cx)),
                    cx,
                )
            }
            None => match &failure {
                Some(failure) => {
                    self.unavailable_card(&image, failure, completed, viewport.width, &p, cx)
                }
                None => div()
                    .px(px(16.0))
                    .py(px(12.0))
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(p.control_border)
                    .text_color(p.muted)
                    .child("Loading image…")
                    .into_any_element(),
            },
        };
        let chat = self.chat.clone();
        let small = move |at: usize, cx: &mut Context<Self>| {
            chat.update(cx, |chat, cx| {
                let image = chat.image_viewer.request.as_ref()?.images.get(at)?.clone();
                chat.chat_image_small(&image, super::gallery::SMALL, cx)
            })
        };
        let gallery = self.gallery.draw(
            index,
            count,
            viewport,
            &p,
            small,
            |this: &mut Self| &mut this.gallery,
            Self::go,
            cx,
        );
        let stop = |element: gpui::Div, cx: &Context<Self>| {
            element.on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
        };
        // React's three actions in one joined group (`.ghostex-chat-image-preview-actions`), inset
        // from the right so the round close button sits beside them, both outside the scrolling
        // layer so zooming and panning never move them.
        // The sidebar tooltip bubble's fill: these float over the picture (CDXC:Tooltips 2026-10-25
        // on `in_window_bubble`). Under glass, the lifted work area colour (CDXC:Theming 2026-11-20).
        let surface = crate::app::native_sidebar::link_chips::in_window_bubble(p.window_glass).fill;
        let surface_hover =
            surface.blend(crate::app::helpers::titlebar_popup_menu_foreground().opacity(0.1));
        // The X takes the top-left corner on macOS and the toolbar the whole right one, as in the
        // Files view's picture viewer (CDXC:AppModal 2026-11-10 in window/round_close_button.rs).
        let close_on_left = crate::app::window::round_close_button::close_buttons_on_left();
        let (download_label, downloading) = {
            let chat = self.chat.read(cx);
            (
                chat.picture_download_label(&image),
                chat.picture_downloading(&image),
            )
        };
        // A picture that cannot be shown carries its own actions in its card (unavailable.rs).
        let toolbar = stop(
            div()
                .absolute()
                .top(px(12.0))
                .right(px(if close_on_left { 12.0 } else { 56.0 }))
                .flex()
                .items_center()
                .rounded(px(8.0))
                .border_1()
                .border_color(p.control_border)
                .bg(surface)
                .overflow_hidden(),
            cx,
        )
        // CDXC:GhostexCapture 2026-11-28 DECISION: User (Q5361): the viewer's toolbar has Mark up, which opens the picture in the Capture editor (picture_markup.rs).
        .when(markup, |bar| {
            bar.child(self.action_button(
                "chat-image-markup",
                || "Mark up".into(),
                "titlebar/pencil.svg",
                false,
                &p,
                cx,
                |this, _, cx| {
                    this.chat
                        .update(cx, |chat, cx| chat.mark_up_viewer_picture(cx))
                },
            ))
        })
        .when(copyable, |bar| {
            let copy_label: gpui::SharedString = ghostex_gx_core::copy_path::copy_path_button(
                self.chat.read(cx).file_computer().as_deref(),
            )
            .into();
            bar.child(self.action_button(
                "chat-image-copy-path",
                move || copy_label.clone(),
                "titlebar/link.svg",
                completed == Some("Path copied"),
                &p,
                cx,
                |this, _, cx| this.chat.update(cx, |chat, cx| chat.copy_viewer_path(cx)),
            ))
        })
        .child(self.action_button(
            "chat-image-save",
            move || download_label().into(),
            "titlebar/download.svg",
            completed == Some("Downloading") && !downloading,
            &p,
            cx,
            |this, _, cx| this.chat.update(cx, |chat, cx| chat.save_viewer_image(cx)),
        ))
        .child(self.action_button(
            "chat-image-copy",
            || "Copy image".into(),
            "titlebar/copy.svg",
            completed == Some("Image copied"),
            &p,
            cx,
            |this, _, cx| this.chat.update(cx, |chat, cx| chat.copy_viewer_image(cx)),
        ));
        let close = stop(
            div()
                .absolute()
                .top(px(12.0))
                .map(|close| {
                    if close_on_left {
                        close.left(px(12.0))
                    } else {
                        close.right(px(12.0))
                    }
                })
                .flex()
                .items_center(),
            cx,
        )
        .child(
            div()
                .id("chat-image-close")
                .role(gpui::Role::Button)
                .aria_label("Close image preview")
                .tab_index(0)
                .size(px(32.0))
                .flex()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(surface)
                .when(p.light, |this| this.border_1().border_color(p.border))
                .chat_cursor_pointer()
                .hover(move |style| style.bg(surface_hover))
                .focus_visible(|style| style.border_1().border_color(p.ring))
                .child(
                    svg()
                        .path("titlebar/x.svg")
                        .size(px(18.0))
                        .text_color(crate::app::helpers::titlebar_popup_menu_foreground()),
                )
                .managed_tooltip_with_placement(ManagedTooltipPlacement::BelowLeft, |window, cx| {
                    crate::app::screenshot_mode::tooltip(IMAGE_VIEWER_CLOSE_TOOLTIP)
                        .build(window, cx)
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.chat.update(cx, |chat, cx| chat.close_image_viewer(cx));
                })),
        );
        div()
            .size_full()
            .relative()
            .track_focus(&self.focus)
            .font_family(p.font.clone())
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            // Under glass the window blurs the chat behind the picture, so a veil of the chat's own
            // colour at 60% (as `glass_veil`) dims it instead of black (CDXC:Theming 2026-11-20 in
            // helpers/chrome_palette.rs; supersedes the black 45% dim under glass).
            .bg(
                if crate::app::helpers::window_glass_active_for(self.chat.read(cx).main_window) {
                    p.background.opacity(0.6)
                } else {
                    gpui::Hsla::from(gpui::rgb(0x000000)).opacity(0.7)
                },
            )
            // With a picture the stage tells a click from a drag (pan.rs).
            .when(!has_picture, |viewer| {
                viewer.on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.chat.update(cx, |chat, cx| chat.close_image_viewer(cx));
                    }),
                )
            })
            // Right-clicking around the picture closes the preview; the picture opens its menu.
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.chat.update(cx, |chat, cx| chat.close_image_viewer(cx));
                }),
            )
            // Captured, not bubbled: a focused action button must never swallow Escape.
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                let handled = match event.keystroke.key.as_str() {
                    "escape" => {
                        this.chat.update(cx, |chat, cx| chat.close_image_viewer(cx));
                        true
                    }
                    "left" | "up" => {
                        this.chat
                            .update(cx, |chat, cx| chat.step_image_viewer(-1, cx));
                        true
                    }
                    "right" | "down" => {
                        this.chat
                            .update(cx, |chat, cx| chat.step_image_viewer(1, cx));
                        true
                    }
                    "enter" | "space" => {
                        this.stage.step();
                        cx.notify();
                        true
                    }
                    _ => false,
                };
                if handled {
                    cx.stop_propagation();
                    window.prevent_default();
                }
            }))
            .child(body)
            .children(gallery)
            .when(failure.is_none(), |viewer| viewer.child(toolbar))
            .child(close)
            .into_any_element()
    }
}
