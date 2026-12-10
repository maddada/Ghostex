//! The composer as its own view, so a keystroke redraws the chat box without telling the chat that
//! anything the transcript reads changed.

use gpui::{
    AnyElement, AppContext as _, Context, IntoElement, ParentElement as _, Render, Styled as _,
    WeakEntity, Window, div,
};

use super::appearance::ChatAppearance;
use super::state::NativeChatView;

/// CDXC:SessionChat 2026-10-01 WHY:
/// The transcript is drawn again whenever the chat itself is notified (transcript_host.rs), and every keystroke notified the chat to repaint the composer, so typing laid out the visible rows on every keystroke (twice, with the unchanged snapshot the chat core also sent then, gx-chat-core core.rs): with an expanded "Worked for" group that was about 20 redraws and 100ms of main-thread time a second in the GPUI web build. The composer is drawn in this view instead, and what only the composer shows (the draft, its pills, the caret's picture, the box's height) notifies this view; the chat still renders around it as its ancestor, which recomputes the composer's inset under the rows, and the transcript is drawn again only if that inset moved. Its state stays on `NativeChatView`, like the transcript's; this view only draws. The maximized composer is drawn by its own window, which follows the chat, so there `notify_composer` notifies the chat.
pub(crate) struct ComposerHost {
    chat: WeakEntity<NativeChatView>,
}

impl Render for ComposerHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.chat.upgrade() {
            Some(chat) => {
                let chat_weak = self.chat.clone();
                chat.update(cx, |chat, cx| {
                    let p = ChatAppearance::current(&chat.snapshot).on_window_glass(
                        crate::app::helpers::window_glass_active_for(chat.main_window),
                    );
                    let maximized = chat.maximized_window.is_some();
                    let content = chat.render_composer(&p, window, cx);
                    if maximized {
                        return content;
                    }
                    let inset = chat.current_transcript_inset.get();
                    let animating = chat.composer_animation.is_animating();
                    let outer_bounds = chat.composer_outer_bounds.clone();
                    let expanded_height = chat.composer_expanded_outer_height.clone();
                    let overlay_travel = chat.composer_overlay_travel.clone();
                    let travel_now =
                        ((chat.composer_animation.collapse_travel(p.scale) * 2.0).round() * 0.5)
                            .max(0.0);
                    let measure = gpui::canvas(
                        move |bounds, window, cx| {
                            outer_bounds.set(bounds);
                            let h = bounds.size.height.as_f32();
                            if h <= 0.0 || !h.is_finite() {
                                return;
                            }
                            let prev = expanded_height.get();
                            if prev > 0.0 && animating {
                                return;
                            }
                            let next = ((h + inset) * 2.0).round() * 0.5;
                            let next_travel = travel_now.min(next);
                            let prev_travel = overlay_travel.get();
                            if (prev - next).abs() < 1.0 && (prev_travel - next_travel).abs() < 1.0
                            {
                                return;
                            }
                            expanded_height.set(next);
                            overlay_travel.set(next_travel);
                            let chat_weak = chat_weak.clone();
                            window.defer(cx, move |_, cx| {
                                let _ = chat_weak.update(cx, |_, cx| cx.notify());
                            });
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0();
                    div()
                        .relative()
                        .w_full()
                        .flex_shrink_0()
                        .child(measure)
                        .child(content)
                        .into_any_element()
                })
            }
            None => div().into_any_element(),
        }
    }
}

impl NativeChatView {
    /// The composer's view, created on the first draw and drawn uncached, so every chat render
    /// draws it too.
    pub(super) fn render_composer_host(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let chat = cx.weak_entity();
        let host = self
            .composer_host
            .get_or_insert_with(|| cx.new(|_| ComposerHost { chat }))
            .clone();
        gpui::AnyView::from(host).into_any_element()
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
