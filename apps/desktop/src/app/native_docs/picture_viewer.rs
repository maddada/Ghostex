//! The full-window picture viewer Files opens a picture in: the chat's image preview, over the
//! whole main window.
//!
//! CDXC:Docs 2026-10-24 SEE-ALSO:
//! The chat's viewer (apps/desktop/src/app/native_chat/image_viewer/) belongs to a chat pane and reads its pictures through the session, so Files draws the same viewer here on the same stage (`PictureStage` in its pan.rs): the picture opens centred, the wheel or a pinch zooms, dragging moves it, and Escape, the close button or a click anywhere closes it. Its copy buttons are the chat's Copy path and Copy image. A change to how the chat's viewer looks belongs in both.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, FocusHandle, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Pixels, Render, Size, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, WeakEntity, Window, WindowBounds, WindowOptions, div, img, point, px, svg,
};
use gpui_component::Root;

use crate::GhostexGpuiApp;
use crate::app::native_chat::appearance::ChatAppearance;
use crate::app::native_chat::image_viewer::pan::PictureStage;

pub(crate) struct DocsPictureViewer {
    app: WeakEntity<GhostexGpuiApp>,
    picture: Arc<gpui::Image>,
    /// The file's full path, for Copy path.
    path: String,
    /// The picture's download as Files had it when this opened, `None` where it offers none.
    download: Option<super::download::DocsDownload>,
    /// The other computer the picture is on.
    computer: Option<String>,
    natural: Option<Size<Pixels>>,
    stage: PictureStage,
    completed: Option<&'static str>,
    focus: FocusHandle,
}

impl super::picture_zoom::DocsPictureHost for GhostexGpuiApp {
    fn docs_active_picture(&self) -> Option<(String, Arc<gpui::Image>)> {
        let document = self.native_docs.active_document()?;
        if document.kind != super::state::DocsFileKind::Image || document.svg_source {
            return None;
        }
        Some((document.path.to_string(), document.image.clone()?))
    }

    fn docs_picture_view(
        &mut self,
        path: &str,
    ) -> Option<&mut super::picture_zoom::DocsPictureView> {
        self.native_docs
            .document_mut(path)
            .map(|document| &mut document.picture)
    }

    fn docs_open_picture_viewer(&mut self, path: &str, cx: &mut Context<Self>) {
        self.native_docs_open_picture_viewer(path, cx);
    }
}

impl GhostexGpuiApp {
    /// Opens `path`'s picture in the full-window viewer.
    pub(crate) fn native_docs_open_picture_viewer(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some(picture) = self
            .native_docs
            .document(path)
            .and_then(|document| document.image.clone())
        else {
            return;
        };
        let Some(main) = self.main_window_handle else {
            return;
        };
        self.native_docs_close_picture_viewer(cx);
        let full_path = {
            let file = std::path::Path::new(path);
            match &self.native_docs.project {
                Some(project) if !file.is_absolute() => {
                    project.absolute_path(file).to_string_lossy().into_owned()
                }
                _ => path.to_string(),
            }
        };
        let computer = self.native_docs_remote_target().and_then(|(reference, _)| {
            self.coordinator_remote_computer_name(&ghostex_gx_core::MachineId::Remote(
                reference.remote_machine_id,
            ))
        });
        let download = self.native_docs_download_of(path);
        let parent = self.parent_ns_view;
        let glass = crate::app::helpers::window_glass_active();
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let result = main
                .update(cx, |_, window, cx| {
                    let origin = window.bounds().origin
                        + point(
                            px(0.0),
                            (window.bounds().size.height - window.viewport_size().height)
                                .max(px(0.0)),
                        );
                    (
                        gpui::Bounds::new(origin, window.viewport_size()),
                        crate::app::window::popup_frame::PopupOwner::of(window, cx),
                    )
                })
                .and_then(|(bounds, owner)| {
                    let display_id = owner.display_for(bounds, cx);
                    let app = app.clone();
                    let take_focus = crate::app::window_activation::may_take_keyboard(cx);
                    cx.open_window(
                        WindowOptions {
                            kind: crate::app::window::popup_frame::child_window_kind(),
                            window_decorations:
                                crate::app::window::popup_frame::child_window_decorations(),
                            #[cfg(target_os = "linux")]
                            x11_parent: Some(main),
                            window_bounds: Some(WindowBounds::Windowed(bounds)),
                            display_id,
                            app_id: crate::gpui_platform_window_app_id(),
                            icon: crate::gpui_platform_window_icon(),
                            focus: take_focus,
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
                        },
                        move |window, cx| {
                            crate::app::window::popup_frame::strip_gpui_popup_window_frame(window);
                            if glass {
                                crate::app::helpers::apply_frosted_menu_blur(window);
                            }
                            crate::app::window::attach_gpui_app_modal_window_to_main_window(
                                window, parent,
                            );
                            #[cfg(target_os = "windows")]
                            crate::app::window::own_gpui_popup_window(window, parent);
                            let natural = super::picture_zoom::natural_size(&picture);
                            let view = cx.new(|cx| {
                                let focus = cx.focus_handle();
                                focus.focus(window, cx);
                                crate::app::window_activation::activate_window_if_frontmost(
                                    window,
                                    cx,
                                    "picture viewer",
                                );
                                DocsPictureViewer {
                                    app,
                                    picture,
                                    path: full_path,
                                    download,
                                    computer,
                                    natural,
                                    stage: PictureStage::default(),
                                    completed: None,
                                    focus,
                                }
                            });
                            cx.new(|cx| {
                                Root::new(view, window, cx)
                                    .bordered(false)
                                    .bg(gpui::transparent_black())
                            })
                        },
                    )
                });
            if let Ok(handle) = result {
                let _ = app.update(cx, |app, _| app.native_docs.picture_viewer = Some(handle));
            }
        });
    }

    pub(crate) fn native_docs_close_picture_viewer(&mut self, cx: &mut Context<Self>) {
        let Some(handle) = self.native_docs.picture_viewer.take() else {
            return;
        };
        let main = self.main_window_handle;
        cx.defer(move |cx| {
            let was_frontmost = crate::app::window_activation::may_take_keyboard(cx);
            let _ = handle.update(cx, |_, window, _| window.remove_window());
            if let Some(main) = main {
                let _ = main.update(cx, |_, window, _| {
                    crate::app::window_activation::activate_window_if_allowed(
                        window,
                        was_frontmost,
                        "picture viewer closed",
                    );
                });
            }
        });
    }
}

impl DocsPictureViewer {
    fn close(&mut self, cx: &mut Context<Self>) {
        let _ = self
            .app
            .update(cx, |app, cx| app.native_docs_close_picture_viewer(cx));
    }

    fn action_button(
        &self,
        id: &'static str,
        // Asked when the tooltip opens: Download says Cancel Download while it runs.
        label: impl Fn() -> gpui::SharedString + 'static,
        icon: &'static str,
        done: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
        action: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> gpui::AnyElement {
        div()
            .id(id)
            .size(px(28.0))
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|style| style.bg(p.input))
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(label()).build(window, cx)
            })
            .child(
                svg()
                    .path(if done { "titlebar/check.svg" } else { icon })
                    .size(px(15.0))
                    .text_color(crate::app::helpers::titlebar_popup_menu_foreground()),
            )
            .on_click(cx.listener(move |this, _, _, cx| action(this, cx)))
            .into_any_element()
    }
}

impl Render for DocsPictureViewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = ChatAppearance::current(&serde_json::Value::Null);
        use crate::app::window::window_name::{file_name, name_window};
        name_window(window, file_name(&self.path), cx);
        if window.focused(cx).is_none() {
            self.focus.focus(window, cx);
        }
        let viewport = window.viewport_size();
        let picture = self.picture.clone();
        let body = self.stage.draw(
            viewport,
            self.natural,
            |size| {
                div()
                    .id("docs-picture-viewer-picture")
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .child(
                        img(picture)
                            .w(size.width)
                            .h(size.height)
                            .object_fit(gpui::ObjectFit::Contain),
                    )
                    .into_any_element()
            },
            |this: &mut Self| &mut this.stage,
            |this, cx| this.close(cx),
            cx,
        );
        // The sidebar tooltip bubble's fill: these float over the picture (CDXC:Tooltips 2026-10-25
        // on `in_window_bubble`).
        let surface = crate::app::native_sidebar::link_chips::in_window_bubble(
            crate::app::helpers::window_glass_active(),
        )
        .fill;
        let surface_hover =
            surface.blend(crate::app::helpers::titlebar_popup_menu_foreground().opacity(0.1));
        let completed = self.completed;
        let copy_path: gpui::SharedString =
            ghostex_gx_core::copy_path::copy_path_button(self.computer.as_deref()).into();
        // The X takes the top-left corner on macOS and the toolbar the whole right one
        // (CDXC:AppModal 2026-11-10 in window/round_close_button.rs).
        let close_on_left = crate::app::window::round_close_button::close_buttons_on_left();
        let toolbar = div()
            .absolute()
            .top(px(12.0))
            .right(px(if close_on_left { 12.0 } else { 56.0 }))
            .flex()
            .items_center()
            .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_PANEL))
            .border_1()
            .border_color(p.control_border)
            .bg(surface)
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.action_button(
                "docs-picture-copy-path",
                move || copy_path.clone(),
                "titlebar/link.svg",
                completed == Some("Path copied"),
                &p,
                cx,
                |this, cx| {
                    crate::app::helpers::gpui_copy_path_to_clipboard(
                        this.path.clone(),
                        this.computer.as_deref(),
                        cx,
                    );
                    this.completed = Some("Path copied");
                    cx.notify();
                },
            ))
            .children(self.download.clone().map(|file| {
                let running = GhostexGpuiApp::is_downloading(&file);
                let asked = file.clone();
                self.action_button(
                    "docs-picture-download",
                    move || {
                        let running = GhostexGpuiApp::is_downloading(&asked);
                        let label = if running {
                            "Cancel Download"
                        } else {
                            "Download"
                        };
                        ghostex_i18n::tr(label).into()
                    },
                    "titlebar/download.svg",
                    completed == Some("Downloading") && !running,
                    &p,
                    cx,
                    move |this, cx| {
                        // The second press cancels, so nothing was saved.
                        let cancels = GhostexGpuiApp::is_downloading(&file);
                        let file = file.clone();
                        let _ = this
                            .app
                            .update(cx, |app, cx| app.native_docs_start_download(file, cx));
                        this.completed = (!cancels).then_some("Downloading");
                        cx.notify();
                    },
                )
            }))
            .child(self.action_button(
                "docs-picture-copy",
                || "Copy image".into(),
                "titlebar/copy.svg",
                completed == Some("Image copied"),
                &p,
                cx,
                |this, cx| {
                    // The tick only for a copy that landed; a failed one says so itself.
                    this.completed =
                        crate::app::helpers::gpui_copy_picture_to_clipboard(&this.picture, cx)
                            .then_some("Image copied");
                    cx.notify();
                },
            ));
        let close = div()
            .absolute()
            .top(px(12.0))
            .map(|close| {
                if close_on_left {
                    close.left(px(12.0))
                } else {
                    close.right(px(12.0))
                }
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("docs-picture-viewer-close")
                    .size(px(32.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(surface)
                    .when(p.light, |this| this.border_1().border_color(p.border))
                    .cursor_pointer()
                    .hover(move |style| style.bg(surface_hover))
                    .child(
                        svg()
                            .path("titlebar/x.svg")
                            .size(px(18.0))
                            .text_color(crate::app::helpers::titlebar_popup_menu_foreground()),
                    )
                    .tooltip(|window, cx| {
                        crate::app::screenshot_mode::tooltip("Close (or click anywhere)")
                            .build(window, cx)
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            );
        // CDXC:Theming 2026-11-20 (decision in helpers/chrome_palette.rs): under glass the
        // backdrop is a veil of the view's own background (the chat's work area colour) at 60%,
        // as `glass_veil` in helpers/window_glass.rs, not black at 45%.
        let dim = if crate::app::helpers::window_glass_active() {
            p.background.opacity(0.6)
        } else {
            gpui::black().opacity(0.7)
        };
        div()
            .size_full()
            .relative()
            .track_focus(&self.focus)
            .font_family(p.font.clone())
            .flex()
            .flex_col()
            .bg(dim)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| this.close(cx)),
            )
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                let handled = match event.keystroke.key.as_str() {
                    "escape" => {
                        this.close(cx);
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
            .child(toolbar)
            .child(close)
    }
}
