//! The ways a picture reaches the Space editor's logo: the file panel, a paste and a file drop. All
//! three end in `load_logo`, so they share one set of checks (`space_editor_logo.rs`).

use super::*;
use gpui::{ClipboardEntry, ClipboardItem, ExternalPaths, WeakEntity};

impl GpuiSpaceEditorModalWindow {
    pub(super) fn logo_chosen(&self) -> bool {
        IconSourceRow::of(self.icon_choice) == IconSourceRow::Logo
    }

    /// Upload logo: the file panel.
    pub(super) fn pick_logo(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(UPLOAD_LOGO.into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.load_logo(move || space_logo_from_path(&path), cx)
            });
        })
        .detach();
    }

    /// The Name field's paste hook, which is also how a browser paste arrives in the web build: a
    /// picture becomes the logo, text is still typed into the name.
    pub(super) fn logo_paste_handler(cx: &Context<Self>) -> ModalPasteHandler {
        let editor: WeakEntity<Self> = cx.entity().downgrade();
        Rc::new(move |clipboard, _window, cx| {
            editor
                .update(cx, |editor, cx| editor.paste_logo(clipboard, cx))
                .unwrap_or(false)
        })
    }

    /// Whether the clipboard held a picture or a file, which then becomes the logo or says why it
    /// cannot. A copied file may come as only its path, so files count as well as image data.
    fn paste_logo(&mut self, clipboard: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        if !self.logo_chosen() {
            return false;
        }
        let image = clipboard.entries().iter().find_map(|entry| match entry {
            ClipboardEntry::Image(image) => Some(image.clone()),
            _ => None,
        });
        if let Some(image) = image {
            self.load_logo(move || space_logo_from_clipboard(&image), cx);
            return true;
        }
        let path = clipboard.entries().iter().find_map(|entry| match entry {
            ClipboardEntry::ExternalPaths(paths) => paths.paths().first().cloned(),
            _ => None,
        });
        let Some(path) = path else {
            return false;
        };
        self.load_logo(move || space_logo_from_path(&path), cx);
        true
    }

    /// Ctrl+V (Cmd+V on macOS) while no text field has the focus, as after picking Uploaded logo in
    /// the dropdown. Returns whether the key was that.
    pub(super) fn paste_logo_key(
        &mut self,
        event: &KeyDownEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let modifiers = event.keystroke.modifiers;
        if event.keystroke.key != "v"
            || !modifiers.secondary(cx)
            || modifiers.number_of_modifiers() != 1
            || !self.logo_chosen()
            || self.name.read(cx).focus_handle(cx).is_focused(window)
        {
            return false;
        }
        let read = crate::app::helpers::gpui_read_clipboard(cx, "spaceLogoPaste");
        // Not in `logo_load`: a picture still loading goes on unless the clipboard has another one.
        self.logo_paste = Some(cx.spawn(async move |this, cx| {
            let clipboard = read.await;
            let _ = this.update(cx, |this, cx| {
                this.logo_paste = None;
                if let Some(clipboard) = clipboard {
                    this.paste_logo(&clipboard, cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
        true
    }

    pub(super) fn drop_logo(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        if !self.logo_chosen() {
            return;
        }
        if let Some(path) = paths.paths().first().cloned() {
            self.load_logo(move || space_logo_from_path(&path), cx);
        }
    }

    /// Whether a picture, or the clipboard that may hold one, is still being read.
    pub(super) fn logo_pending(&self) -> bool {
        self.logo_load.is_some() || self.logo_paste.is_some()
    }

    /// Drops what [`Self::logo_pending`] waits for.
    pub(super) fn cancel_logo_load(&mut self) {
        self.logo_load = None;
        self.logo_paste = None;
    }

    /// Checks and shrinks the picture off the UI thread. A newer picture, Remove logo or another
    /// choice in the dropdown drops one still loading, and Save waits for it.
    fn load_logo(
        &mut self,
        load: impl FnOnce() -> Result<String, &'static str> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.logo_paste = None;
        let logo = cx.background_spawn(async move { load() });
        self.logo_load = Some(cx.spawn(async move |this, cx| {
            let logo = logo.await;
            let _ = this.update(cx, |this, cx| {
                this.logo_load = None;
                match logo {
                    Ok(logo) => {
                        this.logo_error = None;
                        this.set_logo(Some(logo));
                    }
                    Err(message) => this.logo_error = Some(message),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The line under the logo buttons. The web build's GPUI platform delivers no file drops, so a
    /// page only offers paste.
    pub(super) fn logo_hint(&self) -> String {
        let chord = crate::hotkey_label::terminal_overlay_hotkey_chord_label("cmd+v");
        let ways = if cfg!(ghostex_web) {
            format!("paste one with {chord}")
        } else {
            format!("paste one with {chord} or drop a file here")
        };
        if self.logo.is_some() {
            format!("To use another picture, {ways}.")
        } else {
            format!("Upload a picture, {ways}. Until then, the Space keeps its icon.")
        }
    }
}
