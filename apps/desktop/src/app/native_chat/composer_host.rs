//! The composer as its own view, so a keystroke redraws the chat box
//! without telling the chat that anything the transcript reads changed, and transcript-only scroll
//! ticks or scrollbar fades replay the composer from cache.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Styled as _, WeakEntity, Window, div, px,
};

use super::appearance::ChatAppearance;
use super::state::NativeChatView;
use super::transcript_stage::StagePart;

/// CDXC:SessionChat 2026-10-01 WHY:
/// The transcript is drawn again whenever the chat itself is notified (transcript_host.rs), and every keystroke notified the chat to repaint the composer, so typing laid out the visible rows on every keystroke (twice, with the unchanged snapshot the chat core also sent then, gx-chat-core core.rs): with an expanded "Worked for" group that was about 20 redraws and 100ms of main-thread time a second in the GPUI web build. The composer is drawn in this view instead, and what only the composer shows (the draft, its pills, the caret's picture, the box's height) notifies this view; the chat still renders around it as its ancestor, and the transcript is drawn again only if the box's height moved its end. Its state stays on `NativeChatView`, like the transcript's; this view only draws. The maximized composer is drawn by its own window, which follows the chat, so there `notify_composer` notifies the chat.
///
/// When overlaid over a fixed-height `TranscriptHost`, this view fills the transcript stage's
/// bounds (transcript_stage.rs) and bottom-aligns the composer band with
/// `justify_end()`. The empty area above the band has no hitbox so clicks and wheels pass through
/// to the transcript, while the band itself can grow/shrink naturally without 1-frame lag and
/// replays from cache on transcript-only scroll ticks and scrollbar fades.
pub(crate) struct ComposerHost {
    chat: WeakEntity<NativeChatView>,
    drawn_overlay: bool,
    drawn_glass: bool,
    drawn_art_active: bool,
    drawn_maximized: bool,
    drawn_scale: f32,
    drawn_text_width: f32,
}

impl Render for ComposerHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.chat.upgrade() {
            Some(chat) => {
                let chat_weak = self.chat.clone();
                chat.update(cx, |chat, cx| {
                    let glass = crate::app::helpers::window_glass_active_in(window);
                    let art_active = crate::app::helpers::window_art_active();
                    let p = ChatAppearance::current_with_glass(
                        &chat.snapshot,
                        crate::app::helpers::window_glass_active_for(chat.main_window),
                    );
                    let maximized = chat.maximized_window.is_some();
                    let overlay = chat.composer_overlay_active && !maximized;
                    self.drawn_overlay = overlay;
                    self.drawn_glass = glass;
                    self.drawn_art_active = art_active;
                    self.drawn_maximized = maximized;
                    self.drawn_scale = p.scale;
                    self.drawn_text_width = chat.chat_box_drawn_for();

                    let content = chat.render_composer(&p, window, cx);
                    if maximized {
                        return content;
                    }
                    let outer_bounds = chat.composer_outer_bounds.clone();
                    let outer_height = chat.composer_outer_height.clone();
                    let measure = gpui::canvas(
                        move |bounds, window, cx| {
                            outer_bounds.set(bounds);
                            let height = (bounds.size.height.as_f32() * 2.0).round() * 0.5;
                            if height <= 0.0
                                || !height.is_finite()
                                || (outer_height.get() - height).abs() < 0.5
                            {
                                return;
                            }
                            outer_height.set(height);
                            let chat_weak = chat_weak.clone();
                            // Drawn on its own (a keystroke), the box grew without the rows.
                            window.defer(cx, move |_, cx| {
                                let _ = chat_weak.update(cx, |chat, cx| {
                                    if chat.composer_overlay_active
                                        && (chat.rows_end.get() - height).abs() >= 0.5
                                    {
                                        cx.notify();
                                    }
                                });
                            });
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0();
                    let composer_band = div()
                        .relative()
                        .w_full()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .justify_end()
                        .child(measure)
                        .child(content);
                    if !overlay {
                        return composer_band.into_any_element();
                    }
                    let s = p.scale;
                    // The chat box of a card that narrows is still wider than the pane (glide.rs).
                    let over = chat.glide.box_over(chat.pane_width());
                    let bottom_fade = (!glass).then(|| {
                        div()
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .right_0()
                            .h(px(16.0 * s))
                            .bg(gpui::linear_gradient(
                                180.0,
                                gpui::linear_color_stop(p.background.opacity(0.0), 0.0),
                                gpui::linear_color_stop(p.background, 1.0),
                            ))
                            .into_any_element()
                    });
                    div()
                        .size_full()
                        .flex()
                        .flex_col()
                        .justify_end()
                        .items_stretch()
                        // The box's stack ends under the header the rows pass beneath, however low
                        // the pane (low_pane.rs).
                        .pt(px(chat.header_over_chat()))
                        .child(
                            div()
                                .relative()
                                .w_full()
                                .h(px(0.0))
                                .flex_shrink_0()
                                .children(bottom_fade)
                                .child(chat.scroll_bottom_button(cx))
                                .child(chat.render_jump_down_host()),
                        )
                        .child(
                            div()
                                .relative()
                                .mx(px(-over))
                                .min_h_0()
                                .flex()
                                .flex_col()
                                .justify_end()
                                .overflow_hidden()
                                // CDXC:Clipboard 2026-12-12 WHY:
                                // This band occludes the chat's hitbox along with the rows behind it. GPUI only delivers drops to hovered hitboxes, so the band needs the same handlers as the chat: files, and session rows dragged from the sidebar (the pane's own handler never saw those, so the ring stayed and nothing was typed).
                                .occlude()
                                .on_drop(cx.listener(NativeChatView::drop_composer_files))
                                .on_drop(cx.listener(NativeChatView::drop_composer_session_rows))
                                .when(!glass, |band| band.bg(p.background))
                                .child(composer_band),
                        )
                        .into_any_element()
                })
            }
            None => div().into_any_element(),
        }
    }
}

impl NativeChatView {
    /// Returns whether `ComposerHost` needs to re-render this frame based on chat-owned inputs
    /// (excluding direct notifications on `ComposerHost` or its descendants, which GPUI already
    /// tracks in `window.dirty_views`).
    pub(super) fn composer_host_needs_render(
        &self,
        animation_only: bool,
        p: &ChatAppearance,
        glass: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> bool {
        let Some(host) = &self.composer_host else {
            return true;
        };
        if window.view_is_pending_render(host.entity_id())
            || (!animation_only && window.view_was_notified(cx.entity_id()))
            || self.disclosure_motion.borrow().running()
        {
            return true;
        }
        let maximized = self.maximized_window.is_some();
        let overlay = self.composer_overlay_active && !maximized;
        let state = host.read(cx);
        let text_width = self.chat_box_drawn_for();
        state.drawn_overlay != overlay
            || state.drawn_glass != glass
            || state.drawn_art_active != crate::app::helpers::window_art_active()
            || state.drawn_maximized != maximized
            || (state.drawn_scale - p.scale).abs() >= 0.001
            || (state.drawn_text_width - text_width).abs() >= 0.5
    }

    /// The width the chat box is laid out for in this frame.
    fn chat_box_drawn_for(&self) -> f32 {
        let text_width = self.held_text_width.unwrap_or(self.frame_text_width);
        self.glide.box_width().unwrap_or(text_width)
    }

    /// The composer's view: cached as a full-stage overlay when overlaid over a fixed-height
    /// `TranscriptHost` (so transcript scroll ticks and scrollbar fades replay it from cache),
    /// or drawn uncached as a flex sibling in the fallback / maximized paths.
    pub(super) fn render_composer_host(
        &mut self,
        animation_only: bool,
        p: &ChatAppearance,
        glass: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> StagePart {
        let chat = cx.weak_entity();
        let host = self
            .composer_host
            .get_or_insert_with(|| {
                cx.new(|_| ComposerHost {
                    chat,
                    drawn_overlay: false,
                    drawn_glass: false,
                    drawn_art_active: false,
                    drawn_maximized: false,
                    drawn_scale: 0.0,
                    drawn_text_width: 0.0,
                })
            })
            .clone();
        let overlay = self.composer_overlay_active && self.maximized_window.is_none();
        if overlay {
            if self.composer_host_needs_render(animation_only, p, glass, window, cx) {
                window.render_view_this_frame(host.entity_id());
            }
            Box::new(move || {
                gpui::AnyView::from(host.clone())
                    .cached(
                        gpui::StyleRefinement::default()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full(),
                    )
                    .into_any_element()
            })
        } else {
            Box::new(move || gpui::AnyView::from(host.clone()).into_any_element())
        }
    }

    /// Repaints the composer after a change only the composer shows.
    pub(crate) fn notify_composer(&mut self, cx: &mut Context<Self>) {
        match &self.composer_host {
            Some(host) if self.maximized_window.is_none() => {
                let host = host.entity_id();
                gpui::App::notify(cx, host);
            }
            _ => cx.notify(),
        }
    }
}
