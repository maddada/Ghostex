use super::state::NativeChatView;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement, Styled, div, px,
};

impl NativeChatView {
    pub(super) fn scrollable_transcript(
        &self,
        transcript: impl IntoElement,
        cx: &Context<Self>,
    ) -> AnyElement {
        let chat = cx.weak_entity();
        let p = super::appearance::ChatAppearance::current_with_glass(
            &self.snapshot,
            crate::app::helpers::window_glass_active_for(self.main_window),
        );
        let scale = p.scale;
        let overlay = self.composer_overlay_active;
        let composer_outer_bounds = self.composer_outer_bounds.clone();
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            // React's transcript menu trigger wrapped the whole message list, minimap, scrollbar and
            // scroll button included; pills and links stop the press first (transcript_menu.rs).
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    this.transcript_secondary_press(event, window, cx)
                }),
            )
            .child(self.minimap_row(transcript.into_any_element(), cx))
            // Under window glass there is no solid colour to fade into; the ramp would paint a
            // dark band above the composer instead. When the composer overlays the transcript,
            // the fade, toast and scrollbar are drawn around the overlay in `render.rs`.
            .when(
                !overlay && !crate::app::helpers::window_glass_active_for(self.main_window),
                |this: gpui::Div| {
                    this.child(
                        // React masked the viewport's last rows into the composer band
                        // (`--scroll-fade-mask` on `[data-slot='message-scroller-viewport']` in chat.css (deleted 2026-11-06),
                        // deleted on 2026-09-25).
                        // GPUI cannot mask a scrolling list, so the same shape is painted: a plain div with
                        // no id and no interactivity, which registers no hitbox and takes no input.
                        div()
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .right_0()
                            // As tall as the gap under the last row, so at the bottom it fades
                            // only that gap and never the row itself.
                            .h(px(16.0 * p.scale))
                            .bg(gpui::linear_gradient(
                                180.0,
                                gpui::linear_color_stop(p.background.opacity(0.0), 0.0),
                                gpui::linear_color_stop(p.background, 1.0),
                            )),
                    )
                },
            )
            .when(!overlay, |this| {
                this.child(self.transcript_scrollbar())
                    .child(self.scroll_bottom_button(cx))
            })
            .child(self.scroll_bottom_sync(cx))
            .child(self.focused_field_hold_sync())
            .child(self.form_input_reveal_sync(&p))
            .child(
                gpui::canvas(
                    |bounds, _, _| bounds,
                    move |_, bounds, window, _| {
                        let chat = chat.clone();
                        let composer_outer_bounds = composer_outer_bounds.clone();
                        window.on_mouse_event(move |event: &gpui::ScrollEvent, phase, _, cx| {
                            if phase != gpui::DispatchPhase::Capture
                                || !bounds.contains(&event.position)
                                || (overlay
                                    && composer_outer_bounds.get().contains(&event.position))
                                || event.modifiers.control
                            {
                                return;
                            }
                            let Some(chat_entity) = chat.upgrade() else {
                                return;
                            };
                            chat_entity
                                .read(cx)
                                .follow_tail_if_wheel_reaches_end(event, scale);
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .into_any_element()
    }
}
