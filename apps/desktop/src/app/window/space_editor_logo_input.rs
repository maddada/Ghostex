//! A picture of the user's own in a dialog (a Space's logo, a project's icon) and the ways it gets
//! there: the file panel, a paste and a file drop. All three end in `load_picture`, so they share
//! one set of checks (`space_editor_logo.rs`).

use super::super::native_modal_kit::ModalPasteHandler;
use super::space_editor_logo::*;
use gpui::{
    AppContext as _, ClipboardEntry, ClipboardItem, Context, ExternalPaths, KeyDownEvent,
    WeakEntity, Window,
};
use std::rc::Rc;
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct PictureField {
    /// The picture as it is stored (CDXC:Spaces 2026-12-07 in gx-protocol side_state.rs
    /// `is_space_logo`) and its decoded preview.
    pub(crate) url: Option<String>,
    pub(crate) image: Option<Arc<gpui::Image>>,
    /// Why the last file could not become a picture.
    pub(crate) error: Option<&'static str>,
    /// The picture being read, checked and shrunk; dropping it cancels that. Saving waits for it,
    /// or the old picture would be kept.
    load: Option<gpui::Task<()>>,
    /// The clipboard being read for Ctrl+V, which may turn out to hold no picture.
    paste: Option<gpui::Task<()>>,
}

impl PictureField {
    pub(crate) fn new(url: Option<String>) -> Self {
        let mut field = Self::default();
        field.set(url.filter(|url| ghostex_gx_protocol::is_space_logo(url)));
        field
    }

    pub(crate) fn set(&mut self, url: Option<String>) {
        self.image = url
            .as_deref()
            .and_then(space_logo_png)
            .map(|png| Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png)));
        self.url = url;
    }

    /// Whether a picture, or the clipboard that may hold one, is still being read.
    pub(crate) fn pending(&self) -> bool {
        self.load.is_some() || self.paste.is_some()
    }

    /// Drops what [`Self::pending`] waits for, and what the last file was refused for.
    pub(crate) fn settle(&mut self) {
        self.error = None;
        self.load = None;
        self.paste = None;
    }

    pub(crate) fn remove(&mut self) {
        self.settle();
        self.set(None);
    }
}

/// The ways to give a picture besides the button. The web build's GPUI platform delivers no file
/// drops, so a page only offers paste.
pub(crate) fn other_ways() -> String {
    let chord = crate::hotkey_label::terminal_overlay_hotkey_chord_label("cmd+v");
    if cfg!(ghostex_web) {
        format!("paste one with {chord}")
    } else {
        format!("paste one with {chord} or drop a file here")
    }
}

/// A dialog with a [`PictureField`].
pub(crate) trait TakesPicture: Sized + 'static {
    fn picture(&mut self) -> &mut PictureField;
    /// Whether the dialog shows its picture now, so a paste or a drop is meant for it.
    fn picture_chosen(&self) -> bool;
    /// Whether a text field has the keyboard, which handles its own pastes.
    fn typing(&self, window: &Window, cx: &Context<Self>) -> bool;

    /// The upload button: the file panel.
    fn pick_picture(&mut self, prompt: &'static str, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.load_picture(move || space_logo_from_path(&path), cx)
            });
        })
        .detach();
    }

    /// The Name field's paste hook, which is also how a browser paste arrives in the web build: a
    /// picture becomes the picture, text is still typed into the name.
    fn picture_paste_handler(cx: &Context<Self>) -> ModalPasteHandler {
        let editor: WeakEntity<Self> = cx.entity().downgrade();
        Rc::new(move |clipboard, _window, cx| {
            editor
                .update(cx, |editor, cx| editor.paste_picture(clipboard, cx))
                .unwrap_or(false)
        })
    }

    /// Whether the clipboard held a picture or a file, which is then used or says why it cannot be.
    /// A copied file may come as only its path, so files count as well as image data.
    fn paste_picture(&mut self, clipboard: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        if !self.picture_chosen() {
            return false;
        }
        let image = clipboard.entries().iter().find_map(|entry| match entry {
            ClipboardEntry::Image(image) => Some(image.clone()),
            _ => None,
        });
        if let Some(image) = image {
            self.load_picture(move || space_logo_from_clipboard(&image), cx);
            return true;
        }
        let path = clipboard.entries().iter().find_map(|entry| match entry {
            ClipboardEntry::ExternalPaths(paths) => paths.paths().first().cloned(),
            _ => None,
        });
        let Some(path) = path else {
            return false;
        };
        self.load_picture(move || space_logo_from_path(&path), cx);
        true
    }

    /// Ctrl+V (Cmd+V on macOS) while no text field has the focus, as after choosing the picture.
    /// Returns whether the key was that.
    fn paste_picture_key(
        &mut self,
        event: &KeyDownEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let modifiers = event.keystroke.modifiers;
        if event.keystroke.key != "v"
            || !modifiers.secondary(cx)
            || modifiers.number_of_modifiers() != 1
            || !self.picture_chosen()
            || self.typing(window, cx)
        {
            return false;
        }
        let read = crate::app::helpers::gpui_read_clipboard(cx, "spaceLogoPaste");
        // Not in `load`: a picture still loading goes on unless the clipboard has another one.
        self.picture().paste = Some(cx.spawn(async move |this, cx| {
            let clipboard = read.await;
            let _ = this.update(cx, |this, cx| {
                this.picture().paste = None;
                if let Some(clipboard) = clipboard {
                    this.paste_picture(&clipboard, cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
        true
    }

    fn drop_picture(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        if !self.picture_chosen() {
            return;
        }
        if let Some(path) = paths.paths().first().cloned() {
            self.load_picture(move || space_logo_from_path(&path), cx);
        }
    }

    /// Checks and shrinks the picture off the UI thread. A newer picture, removing it or another
    /// choice in the dialog drops one still loading, and Save waits for it.
    fn load_picture(
        &mut self,
        load: impl FnOnce() -> Result<String, &'static str> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.picture().paste = None;
        let picture = cx.background_spawn(async move { load() });
        self.picture().load = Some(cx.spawn(async move |this, cx| {
            let picture = picture.await;
            let _ = this.update(cx, |this, cx| {
                let field = this.picture();
                field.load = None;
                match picture {
                    Ok(url) => {
                        field.error = None;
                        field.set(Some(url));
                    }
                    Err(message) => field.error = Some(message),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}
