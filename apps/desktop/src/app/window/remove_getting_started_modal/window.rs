//! The window, its keys and its buttons; each look draws its own content.
//! SEE-ALSO: apps/desktop/src/app/native_sidebar/getting_started/card.rs (opens it).
use super::super::native_modal_kit::*;
use super::super::settings_modal::tabs::theme::prompt_gallery::artwork_thumbnail_bytes;
use gpui::{
    AnyElement, App, Context, FocusHandle, Image, ImageFormat, IntoElement, KeyDownEvent, Render,
    Window,
};
use std::rc::Rc;
use std::sync::Arc;

pub(crate) const REMOVE_GETTING_STARTED_INITIAL_HEIGHT: f32 = 520.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RemoveLook {
    Crew,
    Scene,
    Map,
}

impl RemoveLook {
    pub(crate) fn width(self) -> f32 {
        match self {
            Self::Crew => 460.0,
            Self::Scene => 640.0,
            Self::Map => 640.0,
        }
    }
}

pub(crate) type RemoveGettingStartedHost = Rc<dyn Fn(bool, &mut App)>;

pub(crate) struct GpuiRemoveGettingStartedModalWindow {
    /// Hears whether to remove it, after the window is gone.
    host: RemoveGettingStartedHost,
    pub(super) palette: ModalPalette,
    look: RemoveLook,
    /// The thumbnail, then the full picture over it.
    pub(super) artwork: Vec<Arc<Image>>,
    pub(super) fit: ModalFit,
    pub(super) focus_handle: FocusHandle,
}

impl GpuiRemoveGettingStartedModalWindow {
    pub(crate) fn new<F: Future<Output = Option<Vec<u8>>> + 'static>(
        palette: ModalPalette,
        look: RemoveLook,
        host: RemoveGettingStartedHost,
        load: impl FnOnce(&'static str) -> F,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        let mut artwork = Vec::new();
        if look == RemoveLook::Scene {
            let id = if palette.light {
                "morning-tide"
            } else {
                "moonwater"
            };
            artwork.extend(
                artwork_thumbnail_bytes(id)
                    .map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Webp, bytes.to_vec()))),
            );
            let full = load(id);
            cx.spawn(async move |this, cx| {
                if let Some(bytes) = full.await {
                    let image = Arc::new(Image::from_bytes(ImageFormat::Webp, bytes));
                    let _ = this.update(cx, |this: &mut Self, cx| {
                        this.artwork.push(image);
                        cx.notify();
                    });
                }
            })
            .detach();
        }
        Self {
            host,
            palette,
            look,
            artwork,
            fit: ModalFit::new(),
            focus_handle,
        }
    }

    pub(super) fn answer(&mut self, remove: bool, window: &mut Window, cx: &mut Context<Self>) {
        window.remove_window();
        (self.host)(remove, cx);
    }

    /// Enter presses the main button, so it keeps the card, as Escape does.
    pub(super) fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(event.keystroke.key.as_str(), "enter" | "escape") {
            self.answer(false, window, cx);
            cx.stop_propagation();
        }
    }

    pub(super) fn buttons(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.palette;
        modal_footer(vec![
            modal_action_button(
                p,
                "remove-getting-started-remove",
                "Remove",
                None,
                ModalButtonTone::Danger,
                false,
                |this: &mut Self, window, cx| this.answer(true, window, cx),
                cx,
            ),
            modal_action_button(
                p,
                "remove-getting-started-keep",
                "Keep it",
                None,
                ModalButtonTone::Primary,
                false,
                |this: &mut Self, window, cx| this.answer(false, window, cx),
                cx,
            ),
        ])
    }
}

impl Render for GpuiRemoveGettingStartedModalWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.look {
            RemoveLook::Crew => self.render_crew(cx),
            RemoveLook::Scene => self.render_scene(cx),
            RemoveLook::Map => self.render_map(cx),
        }
    }
}

impl ModalCornerClose for GpuiRemoveGettingStartedModalWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.answer(false, window, cx);
    }
}
