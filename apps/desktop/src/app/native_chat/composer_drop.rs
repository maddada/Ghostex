//! Text dropped on the chat box: a session row dragged from the sidebar types its link at the
//! caret (the host finds the text, `gx_store/session_mentions.rs`; the chat only takes it).

use super::state::NativeChatView;
use gpui::{Bounds, Context, Pixels, Point, Window, point};

impl NativeChatView {
    /// Whether a drop at `position` (window coordinates) lands on the chat box. A maximized chat
    /// box is drawn in its own window, so the pane under the pointer holds none.
    pub(crate) fn composer_drop_target(&self, position: Point<Pixels>) -> bool {
        if self.maximized_window.is_some() {
            return false;
        }
        let bounds = self.composer_bounds.get();
        bounds.size.width > Pixels::ZERO && bounds.contains(&position)
    }

    /// The same for a chat whose pane rests at `pane`, wherever it is drawn at the moment: Ghostex
    /// Flow's panes move while something is dragged over them.
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) fn composer_drop_target_in(
        &self,
        pane: Bounds<Pixels>,
        position: Point<Pixels>,
    ) -> bool {
        let drawn = self.session_details_pane_bounds().get();
        let moved = point(
            pane.center().x - drawn.center().x,
            pane.bottom() - drawn.bottom(),
        );
        self.composer_drop_target(position - moved)
    }

    /// Rings the chat box while something that would be typed into it is held over it. Returns
    /// whether that changed.
    pub(crate) fn set_composer_drop_hover(&mut self, hover: bool, cx: &mut Context<Self>) -> bool {
        if self.composer_drop_hover == hover {
            return false;
        }
        self.composer_drop_hover = hover;
        self.notify_composer(cx);
        true
    }

    /// Types `text` at the chat box's caret and gives it the keyboard, as typing there would; the
    /// caret keeps its place across blur, and a box that was never focused has it at the draft's
    /// end. A chat whose box is not made yet adds the text to the end of its draft.
    pub(crate) fn insert_composer_drop_text(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_composer_drop_hover(false, cx);
        if text.is_empty() {
            return;
        }
        match self.input.clone() {
            Some(input) => input.update(cx, |input, cx| {
                input.focus(window, cx);
                input.insert(text.to_string(), window, cx);
            }),
            None => {
                let separator =
                    if self.draft.is_empty() || self.draft.ends_with(char::is_whitespace) {
                        ""
                    } else {
                        " "
                    };
                let next = format!("{}{separator}{text}", self.draft);
                self.replace_draft(&next, true, false, cx);
            }
        }
    }
}

impl NativeChatView {
    /// A sidebar row released on the chat box's band. The band hides the pane under it from GPUI's
    /// drop dispatch, so the host gets the drop from here, after this update ends (it updates this
    /// view again to type the link).
    pub(super) fn drop_composer_session_rows(
        &mut self,
        drag: &crate::app::native_sidebar::drag::SidebarDrag,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        let Some(app) = self.config.app.clone() else {
            self.set_composer_drop_hover(false, cx);
            return;
        };
        let chat = cx.entity();
        let drag = drag.clone();
        window.defer(cx, move |window, cx| {
            let _ = app.update(cx, |app, cx| {
                app.drop_sidebar_rows_on_chat_box(&chat, &drag, window, cx);
            });
        });
    }
}
