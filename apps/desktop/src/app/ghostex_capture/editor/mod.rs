//! The screenshot editor: opening it on a fresh capture and what happens to the picture after.

pub(crate) mod export;
mod frame;
pub(crate) mod model;
pub(crate) mod view;

use std::path::PathBuf;

use gpui::{
    App, AppContext as _, Context, WindowBackgroundAppearance, WindowBounds, WindowHandle,
    WindowKind, WindowOptions, px, size,
};
use image::RgbaImage;

use super::placement::{self, Screen};
use super::platform;
use super::save;
use crate::GhostexGpuiApp;
pub(crate) use model::EditSource;
pub(crate) use view::EditorView;

/// The smallest the editor window can be made.
const MIN_WIDTH: f32 = 520.0;
const MIN_HEIGHT: f32 = 320.0;

pub(crate) struct EditorWindow {
    pub(crate) handle: WindowHandle<EditorView>,
    pub(crate) native: Option<platform::NativeWindow>,
    /// The picture as it was when the editor opened, already saved; sent as is when nothing was
    /// changed. A chat box picture has no file here (`EditorTarget::Chat`).
    pub(crate) original: Option<PathBuf>,
    pub(crate) target: EditorTarget,
}

/// Where Enter hands the finished picture.
pub(crate) enum EditorTarget {
    /// The floating prompt box; `Some(number)` is a prompt picture edited again, which Enter
    /// replaces instead of adding a new one.
    Prompt(Option<u32>),
    /// A native chat's chat box: `done` gets the finished picture and whether anything changed.
    Chat(ChatMarkup),
}

/// A picture from a native chat's chat box or image viewer, opened in the editor.
pub(crate) struct ChatMarkup {
    /// The commit button's words: "Save" over an attachment, "Add to chat box" for a new one.
    pub(crate) commit: &'static str,
    pub(crate) done: Box<dyn FnOnce(RgbaImage, bool, &mut App)>,
}

impl EditorTarget {
    fn commit_label(&self) -> &'static str {
        match self {
            EditorTarget::Prompt(_) => "Add to prompt",
            EditorTarget::Chat(chat) => chat.commit,
        }
    }
}

impl GhostexGpuiApp {
    /// Opens the editor on a capture taken from `screen`. `px_per_pt` is the picture's pixels per
    /// point of that screen.
    pub(super) fn open_ghostex_capture_editor(
        &mut self,
        image: RgbaImage,
        original: PathBuf,
        px_per_pt: f32,
        screen: Screen,
        cx: &mut Context<Self>,
    ) {
        let source = EditSource {
            image: std::sync::Arc::new(image),
            marks: Vec::new(),
            px_per_pt,
        };
        self.open_ghostex_capture_editor_on(
            source,
            Some(original),
            EditorTarget::Prompt(None),
            Some(screen),
            cx,
        );
    }

    /**
     * Opens a picture from a native chat's chat box or image viewer in the editor.
     *
     * CDXC:GhostexCapture 2026-11-28 DECISION:
     * User (Q5361): a picture already in the chat box or the chat's image viewer opens in the Capture editor (reused, not a new freehand pen). Saving replaces that attachment in the chat box; a viewer picture that is not an attachment (a sent message's, an agent's) comes back as a new attachment. Discard or Esc changes nothing. A picture still in the editor goes to where it belongs first, as a new capture does.
     */
    pub(crate) fn open_ghostex_capture_editor_for_chat(
        &mut self,
        image: RgbaImage,
        px_per_pt: f32,
        markup: ChatMarkup,
        cx: &mut Context<Self>,
    ) {
        if self.ghostex_capture.editor.is_some() {
            self.commit_open_ghostex_capture_editor(cx);
            let app = cx.weak_entity();
            // The commit is deferred too; this runs after it has closed the editor.
            App::defer(cx, move |cx| {
                let _ = app.update(cx, |app, cx| {
                    app.open_ghostex_capture_editor_for_chat(image, px_per_pt, markup, cx)
                });
            });
            return;
        }
        let source = EditSource {
            image: std::sync::Arc::new(image),
            marks: Vec::new(),
            px_per_pt,
        };
        let screen = placement::pointer_screen(self.ghostex_capture_scale(), cx)
            .or_else(|| placement::home_screen(None, cx));
        self.open_ghostex_capture_editor_on(source, None, EditorTarget::Chat(markup), screen, cx);
    }

    /// Opens the editor where it was last left, at the size it was left at; the first time,
    /// sized to the picture in the middle of `screen` (else the screen under the pointer).
    pub(super) fn open_ghostex_capture_editor_on(
        &mut self,
        source: EditSource,
        original: Option<PathBuf>,
        target: EditorTarget,
        screen: Option<Screen>,
        cx: &mut Context<Self>,
    ) {
        self.close_ghostex_capture_editor(cx);
        let Some(screen) =
            screen.or_else(|| placement::pointer_screen(self.ghostex_capture_scale(), cx))
        else {
            return;
        };
        let visible = screen.visible;
        let shown_width = source.image.width() as f32 / source.px_per_pt;
        let shown_height = source.image.height() as f32 / source.px_per_pt;
        let width = (shown_width + 36.0)
            .max(720.0)
            .min(f32::from(visible.size.width) * 0.86);
        let height = (shown_height + view::TOOLBAR_HEIGHT + 36.0)
            .max(420.0)
            .min(f32::from(visible.size.height) * 0.86);
        let extent = size(px(width), px(height));
        let frame = self
            .ghostex_capture
            .saved
            .editor_frame
            .as_ref()
            .and_then(|saved| placement::restore_frame(saved, extent, cx))
            .unwrap_or_else(|| placement::centered(&screen, extent));
        // A fresh capture starts on a crop; a picture edited again, or one already in a chat,
        // starts on the Pointer.
        let reopened = !matches!(target, EditorTarget::Prompt(None));
        let commit = target.commit_label();
        let app = cx.weak_entity();
        App::defer(cx, move |cx| {
            let owner = app.clone();
            let on_close = app.clone();
            let (bounds, display_id) = crate::app::window::popup_frame::place_global(frame, cx);
            #[cfg(target_os = "linux")]
            let in_use = crate::linux_hyprland::usable_areas::workspace_in_use();
            let result = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    display_id,
                    titlebar: None,
                    focus: true,
                    show: true,
                    kind: if cfg!(target_os = "linux") {
                        crate::app::window::popup_frame::child_window_kind()
                    } else {
                        WindowKind::PopUp
                    },
                    window_decorations: crate::app::window::popup_frame::child_window_decorations(),
                    is_movable: true,
                    is_resizable: true,
                    is_minimizable: false,
                    app_id: crate::gpui_platform_window_app_id(),
                    icon: crate::gpui_platform_window_icon(),
                    window_background: WindowBackgroundAppearance::Transparent,
                    ..Default::default()
                },
                move |window, cx| {
                    crate::app::window::popup_frame::round_popup_window(window, px(12.0), false);
                    crate::app::window::window_name::name_window(window, "Edit screenshot", cx);
                    // The window manager's own key closes it as Escape does, with its place kept.
                    window.on_window_should_close(cx, move |_, cx| {
                        let Some(app) = on_close.upgrade() else {
                            return true;
                        };
                        cx.defer(move |cx| {
                            app.update(cx, |app, cx| app.close_ghostex_capture_editor(cx));
                        });
                        false
                    });
                    let view = cx.new(|cx| EditorView::new(owner, source, reopened, commit, cx));
                    let focus = view.read(cx).focus.clone();
                    focus.focus(window, cx);
                    view
                },
            );
            let Some(app) = app.upgrade() else {
                return;
            };
            let Ok(handle) = result else {
                return;
            };
            let native = handle
                .update(cx, |_, window, _| {
                    #[cfg(target_os = "linux")]
                    if let Some(in_use) = in_use {
                        crate::app::window::screen_points::return_to(window, frame, in_use);
                    }
                    crate::app::helpers::cef_parent_native_view(window)
                        .ok()
                        .map(|view| view as usize)
                })
                .ok()
                .flatten();
            if let Some(native) = native {
                platform::prepare_floating_window(native, true);
                platform::make_resizable(native, size(px(MIN_WIDTH), px(MIN_HEIGHT)));
                #[cfg(target_os = "linux")]
                crate::app::window::screen_points::leave_room_for_shadow(
                    handle.into(),
                    native,
                    frame,
                    cx,
                );
            }
            app.update(cx, |app, cx| {
                app.ghostex_capture.editor = Some(EditorWindow {
                    handle,
                    native,
                    original,
                    target,
                });
                cx.notify();
            });
        });
    }

    /// Sends the picture in an open editor to the prompt box, as Enter would.
    pub(super) fn commit_open_ghostex_capture_editor(&mut self, cx: &mut Context<Self>) {
        let Some(handle) = self
            .ghostex_capture
            .editor
            .as_ref()
            .map(|editor| editor.handle)
        else {
            return;
        };
        let app = cx.weak_entity();
        App::defer(cx, move |cx| {
            let Ok((image, edited, source)) = handle.update(cx, |view, _, _| view.take_result())
            else {
                return;
            };
            let _ = app.update(cx, |app, cx| {
                app.ghostex_capture_editor_done(image, edited, source, cx)
            });
        });
    }

    pub(crate) fn close_ghostex_capture_editor(&mut self, cx: &mut Context<Self>) {
        self.remember_ghostex_capture_editor_frame(cx);
        if let Some(editor) = self.ghostex_capture.editor.take() {
            let handle = editor.handle;
            App::defer(cx, move |cx| {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            });
        }
    }

    /// The picture for the prompt: the original file when nothing changed, else an edited copy.
    /// A chat box picture has none: it goes back to its chat from memory.
    fn ghostex_capture_editor_file(
        &mut self,
        image: &RgbaImage,
        edited: bool,
        cx: &mut Context<Self>,
    ) -> Option<PathBuf> {
        let original = self.ghostex_capture.editor.as_ref()?.original.clone()?;
        if !edited {
            return Some(original);
        }
        match save::save_png(image, true) {
            Ok(path) => {
                save::keep_in_library(&path, cx);
                Some(path)
            }
            Err(_) => Some(original),
        }
    }

    pub(super) fn ghostex_capture_editor_done(
        &mut self,
        image: RgbaImage,
        edited: bool,
        source: EditSource,
        cx: &mut Context<Self>,
    ) {
        let path = self.ghostex_capture_editor_file(&image, edited, cx);
        // Closing remembers the frame, so the target is taken out only after it.
        self.remember_ghostex_capture_editor_frame(cx);
        let Some(editor) = self.ghostex_capture.editor.take() else {
            return;
        };
        let handle = editor.handle;
        App::defer(cx, move |cx| {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        });
        match editor.target {
            EditorTarget::Chat(chat) => {
                let done = chat.done;
                App::defer(cx, move |cx| done(image, edited, cx));
            }
            EditorTarget::Prompt(replacing) => {
                let Some(path) = path else {
                    return;
                };
                match replacing {
                    Some(number) => {
                        self.replace_ghostex_capture_attachment(number, path, image, source, cx)
                    }
                    None => self.add_ghostex_capture_attachment(path, image, source, cx),
                }
            }
        }
    }

    pub(super) fn ghostex_capture_editor_copy(
        &mut self,
        image: RgbaImage,
        edited: bool,
        cx: &mut Context<Self>,
    ) {
        let _ = self.ghostex_capture_editor_file(&image, edited, cx);
        let mut png = Vec::new();
        if image
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .is_err()
        {
            crate::app::helpers::gpui_copy_failed_feedback("Couldn't copy the image", cx);
            return;
        }
        crate::app::helpers::gpui_copy_picture_to_clipboard(
            &gpui::Image::from_bytes(gpui::ImageFormat::Png, png),
            cx,
        );
    }
}
