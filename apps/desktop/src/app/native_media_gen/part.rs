//! What the Library page draws and asks of Media Gen (`native_library/render.rs`).

use std::rc::Rc;
use std::sync::Arc;

use gpui::{AnyElement, App, Context, RenderImage, Window};

use super::model::MediaGenPage;
use crate::app::window::native_modal_kit::ModalPalette;

/// The picture in the details: the Library's small one, for a film too, and what a press on it does.
pub(crate) struct OpenPicture {
    pub(crate) small: Option<Arc<RenderImage>>,
    pub(crate) open: Rc<dyn Fn(&mut Window, &mut App)>,
}

impl MediaGenPage {
    /// How wide the page is it is drawn on.
    pub(crate) fn fit(&self, width: f32) {
        self.bar.width.set(width);
    }

    /// Whether the page has no room for the list beside the details.
    pub(crate) fn is_narrow(&self) -> bool {
        self.narrow()
    }

    /// The box under the list, and its open menu.
    pub(crate) fn render_box(
        &mut self,
        p: &ModalPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Option<AnyElement>) {
        self.sync_text(window, cx);
        (self.bottom(p, cx), self.open_menu(p, window, cx))
    }

    /// The details of what is picked.
    pub(crate) fn render_details(
        &self,
        p: &ModalPalette,
        shown: Option<OpenPicture>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let item = self.selected()?;
        Some(self.render_inspector(p, item, shown, cx))
    }

    /// What is picked, once its details are here.
    pub(crate) fn picked(&self) -> Option<&str> {
        self.selected().map(|item| item.id.as_str())
    }

    /// The Library's kind of file under the tab that is on.
    pub(crate) fn shown_kind(&self) -> Option<&'static str> {
        self.filter.library_kind()
    }

    /// Whether something was made or deleted since this was last asked.
    pub(crate) fn take_made_something(&mut self) -> bool {
        std::mem::take(&mut self.made)
    }

    /// Whether Media Gen is waiting for the user to pick a picture to edit.
    pub(crate) fn wants_edit_picture(&self, cx: &App) -> bool {
        self.kind == super::model::GenKind::Edit
            && self.ref_image_input.read(cx).value().trim().is_empty()
    }

    /// Uses a picture from the Library or gallery as the image to edit.
    pub(crate) fn use_picture_to_edit(
        &mut self,
        path: &str,
        thumb: Option<Arc<RenderImage>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.kind != super::model::GenKind::Edit {
            self.set_kind(super::model::GenKind::Edit, cx);
        }
        if self.filter != super::model::GalleryFilter::All {
            self.set_filter(super::model::GenKind::Edit.filter(), cx);
        }
        self.set_source_with_thumb(path, thumb, window, cx);
    }

    /// Escape and the keys of the model menu; `false` for one that is not Media Gen's.
    pub(crate) fn key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if self.model_menu_key(key, cx) {
            return true;
        }
        if key != "escape" {
            return false;
        }
        if self.bar.menu.is_some() {
            self.close_menu(cx);
        } else if self.selected_id.take().is_some() {
            cx.notify();
        } else {
            return false;
        }
        true
    }
}
