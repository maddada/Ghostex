use super::*;

impl GpuiAppToastWindow {
    // CDXC:AppModal 2026-12-21 WHY: #1974. The input can expand and the Browser panel can
    // narrow the chat. Keep Undo below the header, in the main window, with its natural height.
    // The popup's character estimate cannot account for the inline button or wrapped titles.
    pub(crate) fn sync_undo(
        view: &mut Option<gpui::Entity<Self>>,
        all: &[GpuiAppToast],
        cx: &mut gpui::Context<GhostexGpuiApp>,
    ) -> Vec<GpuiAppToast> {
        let (undo, remaining): (Vec<_>, Vec<_>) =
            all.iter().cloned().partition(GpuiAppToast::is_undo);
        if !undo.is_empty() || view.is_some() {
            Self::sync_view(view, undo, cx);
        }
        remaining
    }

    pub(crate) fn sync_view(
        view: &mut Option<gpui::Entity<Self>>,
        toasts: Vec<GpuiAppToast>,
        cx: &mut gpui::Context<GhostexGpuiApp>,
    ) {
        if toasts.is_empty() {
            *view = None;
        } else if let Some(view) = view {
            view.update(cx, |view, cx| view.set_toasts(toasts, cx));
        } else {
            let app = cx.weak_entity();
            *view = Some(cx.new(|_| Self {
                app,
                toasts,
                hovered_toast_id: None,
                hovered_switch_button: None,
                blur_region: Vec::new(),
            }));
        }
        cx.notify();
    }

    pub(crate) fn undo_overlay(view: &gpui::Entity<Self>) -> AnyElement {
        gpui::deferred(
            div()
                .absolute()
                .top(px(64.0))
                .left(px(12.0))
                .right(px(12.0))
                .flex()
                .justify_center()
                .child(
                    div()
                        .w_full()
                        .max_w(px(GPUI_APP_TOAST_WIDTH))
                        .child(view.clone()),
                ),
        )
        // A header menu opens into this area and must stay clickable (in_window_popup.rs, 25).
        .with_priority(24)
        .into_any_element()
    }
}
