//! The composer as its own view, so a keystroke or scroll collapse/expand redraws the chat box
//! without telling the chat that anything the transcript reads changed, and transcript-only scroll
//! ticks or scrollbar fades replay the composer from cache.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Styled as _, WeakEntity, Window, div, px,
};

use super::appearance::ChatAppearance;
use super::state::NativeChatView;

/// CDXC:SessionChat 2026-10-01 WHY:
/// The transcript is drawn again whenever the chat itself is notified (transcript_host.rs), and every keystroke notified the chat to repaint the composer, so typing laid out the visible rows on every keystroke (twice, with the unchanged snapshot the chat core also sent then, gx-chat-core core.rs): with an expanded "Worked for" group that was about 20 redraws and 100ms of main-thread time a second in the GPUI web build. The composer is drawn in this view instead, and what only the composer shows (the draft, its pills, the caret's picture, the box's height) notifies this view; the chat still renders around it as its ancestor, which recomputes the composer's inset under the rows, and the transcript is drawn again only if that inset moved. Its state stays on `NativeChatView`, like the transcript's; this view only draws. The maximized composer is drawn by its own window, which follows the chat, so there `notify_composer` notifies the chat.
///
/// When overlaid over a fixed-height `TranscriptHost`, this view fills the transcript stage's
/// bounds via `.cached(absolute().inset_0())` and bottom-aligns the composer band with
/// `justify_end()`. The empty area above the band has no hitbox so clicks and wheels pass through
/// to the transcript, while the band itself can grow/shrink naturally without 1-frame lag and
/// replays from cache on transcript-only scroll ticks and scrollbar fades.
pub(crate) struct ComposerHost {
    chat: WeakEntity<NativeChatView>,
    drawn_overlay: bool,
    drawn_glass: bool,
    drawn_art_active: bool,
    drawn_maximized: bool,
    drawn_collapsed: bool,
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
                    self.drawn_collapsed = chat.composer_collapsed();
                    self.drawn_scale = p.scale;
                    self.drawn_text_width = chat.held_text_width.unwrap_or(chat.frame_text_width);

                    let content = chat.render_composer(&p, window, cx);
                    if maximized {
                        return content;
                    }
                    let animating = chat.composer_animation.is_animating();
                    let collapsed = chat.composer_animation.shown_collapsed();
                    let outer_bounds = chat.composer_outer_bounds.clone();
                    let expanded_height = chat.composer_expanded_outer_height.clone();
                    let collapsed_height = chat.composer_collapsed_outer_height.clone();
                    let overlay_travel = chat.composer_overlay_travel.clone();
                    let travel_now =
                        ((chat.composer_animation.collapse_travel(p.scale) * 2.0).round() * 0.5)
                            .max(0.0);
                    let measure = gpui::canvas(
                        move |bounds, window, cx| {
                            outer_bounds.set(bounds);
                            let h = (bounds.size.height.as_f32() * 2.0).round() * 0.5;
                            if h <= 0.0 || !h.is_finite() {
                                return;
                            }
                            let prev_expanded = expanded_height.get();
                            if prev_expanded > 0.0 && animating {
                                return;
                            }
                            let prev_collapsed = collapsed_height.get();
                            if collapsed {
                                if prev_expanded <= 0.0 {
                                    let est_expanded = ((h + travel_now) * 2.0).round() * 0.5;
                                    collapsed_height.set(h);
                                    expanded_height.set(est_expanded);
                                    overlay_travel.set(travel_now.min(est_expanded));
                                } else if prev_collapsed <= 0.0 {
                                    collapsed_height.set(h);
                                    if h > prev_expanded {
                                        expanded_height.set(h);
                                    }
                                } else {
                                    if (prev_collapsed - h).abs() < 1.0 {
                                        return;
                                    }
                                    // A structural change while collapsed (e.g. a banner or card
                                    // appearing above the box) shifts both resting heights equally.
                                    let delta = h - prev_collapsed;
                                    collapsed_height.set(h);
                                    expanded_height.set((prev_expanded + delta).max(h));
                                }
                            } else {
                                let next_travel = travel_now.min(h);
                                let prev_travel = overlay_travel.get();
                                let travel_changed = prev_collapsed <= 0.0
                                    && (prev_travel - next_travel).abs() >= 1.0;
                                if (prev_expanded - h).abs() < 1.0 && !travel_changed {
                                    return;
                                }
                                expanded_height.set(h);
                                if prev_collapsed > 0.0 && h < prev_collapsed {
                                    collapsed_height.set(h);
                                }
                                overlay_travel.set(next_travel);
                            }
                            let chat_weak = chat_weak.clone();
                            window.defer(cx, move |_, cx| {
                                let _ = chat_weak.update(cx, |_, cx| cx.notify());
                            });
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0();
                    let composer_band = div()
                        .relative()
                        .w_full()
                        .flex_shrink_0()
                        .child(measure)
                        .child(content);
                    if !overlay {
                        return composer_band.into_any_element();
                    }
                    let s = p.scale;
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
                    let composer_backdrop = if glass {
                        crate::app::helpers::window_art_exact_backdrop(cx)
                    } else {
                        None
                    };
                    let composer_art_panel = if glass {
                        chat.art_reading_panel(&p)
                    } else {
                        None
                    };
                    div()
                        .size_full()
                        .flex()
                        .flex_col()
                        .justify_end()
                        .items_stretch()
                        .child(
                            div()
                                .relative()
                                .w_full()
                                .h(px(0.0))
                                .children(bottom_fade)
                                .child(chat.scroll_bottom_button(cx))
                                .child(chat.render_jump_down_host()),
                        )
                        .child(
                            div()
                                .relative()
                                .w_full()
                                .flex_shrink_0()
                                .overflow_hidden()
                                // CDXC:Clipboard 2026-12-12 WHY:
                                // This band occludes the chat's hitbox along with the rows behind it. GPUI only delivers drops to hovered hitboxes, so the band needs the same handlers as the chat: files, and session rows dragged from the sidebar (the pane's own handler never saw those, so the ring stayed and nothing was typed).
                                .occlude()
                                .on_drop(cx.listener(NativeChatView::drop_composer_files))
                                .on_drop(cx.listener(NativeChatView::drop_composer_session_rows))
                                .when(!glass, |band| band.bg(p.background))
                                .children(composer_backdrop)
                                .children(composer_art_panel)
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
            || self.composer_animation.is_animating()
            || self.disclosure_motion.borrow().running()
        {
            return true;
        }
        let maximized = self.maximized_window.is_some();
        let overlay = self.composer_overlay_active && !maximized;
        let state = host.read(cx);
        let text_width = self.held_text_width.unwrap_or(self.frame_text_width);
        state.drawn_overlay != overlay
            || state.drawn_glass != glass
            || state.drawn_art_active != crate::app::helpers::window_art_active()
            || state.drawn_maximized != maximized
            || state.drawn_collapsed != self.composer_collapsed()
            || (state.drawn_scale - p.scale).abs() >= 0.001
            || (state.drawn_text_width - text_width).abs() >= 0.5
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
    ) -> AnyElement {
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
                    drawn_collapsed: false,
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
            gpui::AnyView::from(host)
                .cached(gpui::StyleRefinement::default().absolute().inset_0())
                .into_any_element()
        } else {
            gpui::AnyView::from(host).into_any_element()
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
