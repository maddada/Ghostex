//! Rename and Delete for a drawing, from its ⋯ in the switcher: the Files view's rename dialog
//! look (native_docs/rename_dialog.rs) over the Canvas view. A browser page cannot sit under GPUI
//! content, so while a dialog is up the drawing's page shows its picture instead
//! (`app/element/page_cover.rs`).

use gpui::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, ParentElement as _, Styled as _, Subscription, Window, deferred,
    div, px,
};
use gpui_component::input::{InputEvent, InputState};

use super::{CANVAS_DELETE_GOES_TO_TRASH, drawing_name};
use crate::GhostexGpuiApp;
use crate::app::window::native_modal_kit::*;

const DIALOG_WIDTH: f32 = 420.0;

pub(crate) enum CanvasDialogKind {
    Rename { input: Entity<InputState> },
    Delete,
}

pub(crate) struct CanvasDialog {
    pub(crate) project_id: String,
    pub(crate) file: String,
    pub(crate) kind: CanvasDialogKind,
    pub(crate) error: Option<String>,
    /// The window behind the dialog, blurred as it opened (helpers/frozen_glass.rs).
    frozen: Option<crate::app::helpers::FrozenGlass>,
    _subscription: Option<Subscription>,
}

impl super::CanvasState {
    /// The dialog over this project's drawing.
    pub(crate) fn dialog_of(&self, project_id: &str) -> Option<&CanvasDialog> {
        self.dialog
            .as_ref()
            .filter(|dialog| dialog.project_id == project_id)
    }
}

impl GhostexGpuiApp {
    pub(crate) fn canvas_open_rename(
        &mut self,
        file: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.canvas_project() else {
            return;
        };
        let pane = self.view_scope().cloned();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(drawing_name(file)));
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    this.in_view_scope(pane.as_ref(), |this| this.canvas_submit_dialog(window, cx));
                }
                InputEvent::Change => {
                    if let Some(dialog) = this.canvas.dialog.as_mut() {
                        dialog.error = None;
                    }
                    cx.notify();
                }
                _ => {}
            },
        );
        crate::app::native_docs::actions::focus_and_select_all(&input, window);
        let frozen = crate::app::ghostex_capture::own_window::freeze_shown_window(window);
        self.canvas.dialog = Some(CanvasDialog {
            project_id: project.id,
            file: file.to_string(),
            kind: CanvasDialogKind::Rename { input },
            error: None,
            frozen,
            _subscription: Some(subscription),
        });
        self.canvas_sync_page(cx);
    }

    pub(crate) fn canvas_open_delete(
        &mut self,
        file: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.canvas_project() else {
            return;
        };
        let frozen = crate::app::ghostex_capture::own_window::freeze_shown_window(window);
        self.canvas.dialog = Some(CanvasDialog {
            project_id: project.id,
            file: file.to_string(),
            kind: CanvasDialogKind::Delete,
            error: None,
            frozen,
            _subscription: None,
        });
        self.canvas_sync_page(cx);
    }

    pub(crate) fn canvas_close_dialog(&mut self, cx: &mut Context<Self>) {
        if let Some(dialog) = self.canvas.dialog.take() {
            if let Some(frozen) = dialog.frozen {
                frozen.forget(cx);
            }
            self.canvas_sync_page(cx);
        }
    }

    fn canvas_submit_dialog(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.canvas.dialog.as_ref() else {
            return;
        };
        let file = dialog.file.clone();
        let result = match &dialog.kind {
            CanvasDialogKind::Rename { input } => {
                let name = input.read(cx).value().to_string();
                self.canvas_rename_drawing(&file, &name, cx)
            }
            CanvasDialogKind::Delete => self.canvas_delete_drawing(&file, cx),
        };
        match result {
            Ok(()) => self.canvas_close_dialog(cx),
            Err(error) => {
                if let Some(dialog) = self.canvas.dialog.as_mut() {
                    dialog.error = Some(error);
                }
                cx.notify();
            }
        }
    }

    /// The dialog over the Canvas view, or `None` when none is open.
    pub(crate) fn render_canvas_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let project = self.canvas_project()?;
        let dialog = self.canvas.dialog_of(&project.id)?;
        let p = self.gpui_native_notice_palette();
        let name = drawing_name(&dialog.file);
        let error = dialog.error.clone();
        let (title, description, action, body): (String, Option<String>, &str, Option<AnyElement>) =
            match &dialog.kind {
                CanvasDialogKind::Rename { input } => {
                    let field = modal_text_input(&p, input, false, window, cx);
                    (
                        "Rename drawing".to_string(),
                        None,
                        "Rename",
                        Some(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(8.0))
                                .child(modal_section_title(&p, "Name"))
                                .child(field)
                                .into_any_element(),
                        ),
                    )
                }
                CanvasDialogKind::Delete => (
                    format!("Delete “{name}”?"),
                    Some(
                        if CANVAS_DELETE_GOES_TO_TRASH {
                            "It moves to the Trash."
                        } else {
                            "This can't be undone."
                        }
                        .to_string(),
                    ),
                    "Delete",
                    None,
                ),
            };
        let empty = match &dialog.kind {
            CanvasDialogKind::Rename { input } => input.read(cx).value().trim().is_empty(),
            CanvasDialogKind::Delete => false,
        };
        let cancel = modal_action_button(
            &p,
            "canvas-dialog-cancel",
            "Cancel",
            None,
            ModalButtonTone::Neutral,
            false,
            |this: &mut Self, _window, cx| this.canvas_close_dialog(cx),
            cx,
        );
        let submit = modal_action_button(
            &p,
            "canvas-dialog-submit",
            action,
            None,
            ModalButtonTone::Neutral,
            empty,
            |this: &mut Self, window, cx| this.canvas_submit_dialog(window, cx),
            cx,
        );
        let glass = if p.glass {
            crate::app::helpers::card_glass(
                dialog.frozen.as_ref(),
                hsla(p.solid_surface),
                px(MODAL_RADIUS_SECTION),
                p.light,
                crate::app::helpers::CardPlace::InWindow,
            )
        } else {
            crate::app::helpers::CardGlass {
                fill: hsla(p.surface),
                radius: px(MODAL_RADIUS_SECTION),
                backdrop: None,
            }
        };
        let card = div()
            .id("canvas-dialog")
            .w(px(DIALOG_WIDTH))
            .max_w_full()
            .flex()
            .flex_col()
            .gap(px(MODAL_SECTION_GAP))
            .p(px(MODAL_WINDOW_PADDING))
            .rounded(px(MODAL_RADIUS_SECTION))
            .relative()
            .rounded(glass.radius)
            .bg(glass.fill)
            .children(glass.backdrop)
            .border_1()
            .border_color(hsla(p.hairline))
            .shadow_xl()
            .font_family(MODAL_UI_FONT)
            .text_size(px(14.0))
            .line_height(px(20.0))
            .text_color(hsla(p.foreground))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(modal_header(&p, title, description))
            .children(body)
            .children(error.map(|error| modal_error(&p, error)))
            .child(modal_footer(vec![cancel, submit]));
        Some(
            deferred(
                div()
                    .id("canvas-dialog-backdrop")
                    .absolute()
                    .inset_0()
                    .child(crate::app::element::page_cover())
                    .flex()
                    .items_center()
                    .justify_center()
                    .p(px(16.0))
                    .bg(crate::app::helpers::glass_veil(gpui::black().opacity(0.3)))
                    .occlude()
                    .on_key_down(self.view_listener(
                        cx,
                        |this, event: &KeyDownEvent, window, cx| {
                            match event.keystroke.key.as_str() {
                                "escape" => this.canvas_close_dialog(cx),
                                "enter"
                                    if matches!(
                                        this.canvas.dialog.as_ref().map(|dialog| &dialog.kind),
                                        Some(CanvasDialogKind::Delete)
                                    ) =>
                                {
                                    this.canvas_submit_dialog(window, cx)
                                }
                                _ => return,
                            }
                            cx.stop_propagation();
                        },
                    ))
                    .on_mouse_down(
                        MouseButton::Left,
                        self.view_listener(cx, |this, _, _window, cx| {
                            this.canvas_close_dialog(cx);
                            cx.stop_propagation();
                        }),
                    )
                    .child(card),
            )
            .with_priority(3)
            .into_any_element(),
        )
    }
}
